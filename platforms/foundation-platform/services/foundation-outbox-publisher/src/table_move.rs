//! Catalog tables whose writer moved to AWS move their rows once to the AWS ledger, and stay read-only on
//! the host (root ADR-0635 for the lineage steward tables, coordinator 2026-12-03; its 2026-12-04 addendum
//! for the industrial-complex canonical tables, W130).
//!
//! A table here is written by a run that moved to AWS and, on the host, by foundation-api, which stays there
//! until the staff plane moves (Dawneer reads through it). The two ledgers are not connected (ADR-0616 A1b),
//! so a row written on the host after the move would never reach AWS. Each group ([`MOVES`]) therefore:
//!
//! - is read-only for foundation-api on the host (infra/compose/moved-tables-read-only-here.sql, which names
//!   the same tables; orchestration/tests/test_table_move.py keeps the two in step);
//! - is exported once (inside `export-bronze-ledger-rows`, the host job `bronze_ledger_export`): every row of
//!   its tables as one create-only object, `<prefix><date>-<name>.jsonl.gz`, and never again once one exists.
//!   It is refused while foundation-api may still write any of them: the deploy takes the write away before
//!   its jobs start, so a write left means the host did not;
//! - is imported (inside `import-bronze-ledger-rows`, the rollout's one-off on AWS) in one transaction, each
//!   row as it was (ids and every timestamp), table by table in the order the references need; a row already
//!   there is kept, so a second import inserts nothing. The import prints the export's counts beside what it
//!   inserted: the before and after of the move.
//!
//! Groups:
//!
//! - `lineage-stewardship`: the five steward tables. The fold reads a decision with its review item, and the
//!   run's next load replaces the items whole anyway, so all five move, not only the people's records.
//! - `vector-tile-ledger` (v2 of `vector-tile-publication`, whose export the AWS ledger refused on a PostGIS-era
//!   release, 2026-12-09): the map tile publication ledger (root ADR-0618 2026-12-09 addendum, W135): the
//!   four tile units, the releases they serve or fall back to (and the releases those were readdressed from),
//!   their revisions, layers and source assets, and the runtime manifest the pointer names, with the
//!   `source_record` and `file_asset` rows they reference (copied: other writers keep writing those on the host).
//!   The tile bakes run on AWS and write the next release there. The history before stays in the host's
//!   read-only copy. A unit names its active release and a release its unit, so the unit's release columns are
//!   written after the releases (`deferred`). The import connects as the AWS ledger's publisher role, the one role
//!   that may insert publication revisions (infra/aws/foundation-runtime-grants-aws.sql).
//! - `industrial-complex`: the canonical complexes and the ledger of the ids they retired (root ADR-0250). The
//!   load that writes them (`industrial_complex_canonical_load`) runs on AWS; the host's copy is the one the
//!   AWS load continues, so it keeps each row's `created_at` and `version` and emits no event for a complex the
//!   host already announced.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use foundation_outbox::R2ObjectStorage;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::bronze_epoch::put_create_only;
use crate::bronze_ledger_move::{gzip, parse_rows, EXPORT_PREFIX, EXPORT_SUFFIX};

/// The groups, as config/table-moves.contract.json declares them (the import and the host's read-only grant read
/// the same file).
const CONTRACT: &str = include_str!("../../../config/table-moves.contract.json");

/// One group of tables that moves together.
#[derive(Debug, Deserialize)]
pub(crate) struct TableMove {
    /// The name its export carries where a source's export carries its slug.
    pub(crate) name: String,
    schema: String,
    decision: String,
    /// Its tables and their keys, in the order an import writes them.
    tables: Vec<(String, String)>,
    /// A table whose rows reference rows of the same table: each row is written after the one it references.
    self_reference: Option<SelfReference>,
    /// Tables whose rows the group's rows reference and which other writers still write on the host: their
    /// referenced rows are copied with the group, the host keeps their write (W135: `source_record`, `file_asset`).
    #[serde(default)]
    copied: Vec<String>,
    /// The rows of a table the export holds, as a predicate on its row `t`; a table not named holds all.
    /// `{name}` stands for the subquery `sets.name`, which may itself name a set before it.
    #[serde(default)]
    rows: BTreeMap<String, String>,
    #[serde(default)]
    sets: BTreeMap<String, String>,
    /// A table's exported row as an expression of its row `t` in place of `to_jsonb(t)`, its sets written out as
    /// in `rows` (W135 v2: a unit's fallback naming a release not moved is left empty for AWS; the host's row is
    /// untouched).
    #[serde(default)]
    exported_as: BTreeMap<String, String>,
    /// A table's foreign keys the moved rows leave empty, each with its reason: the export refuses a row that fills
    /// one (orchestration/tests/test_table_move.py fails on a foreign key into a table no group moves before it,
    /// unless it is declared here).
    #[serde(default)]
    unused_references: BTreeMap<String, Vec<UnusedReference>>,
    /// Columns that reference rows written later (a cycle, which no table order breaks): the import writes
    /// them empty and sets them once every row is in.
    #[serde(default)]
    deferred: Option<Deferred>,
    /// The group imports into a ledger holding none of this table's rows, once: a ledger already holding the
    /// export's rows is left as it is (the rows moved and the ledger wrote on), one holding only rows of its own
    /// is refused (the AWS ledger began its own, so the export would fork it).
    #[serde(default)]
    once: Option<String>,
    /// Settings the import's transaction takes first (`set_config(name, value, true)`), as the tables' own
    /// writers take them: the publication revisions admit a row only under the publisher's capability.
    #[serde(default)]
    session: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct UnusedReference {
    columns: Vec<String>,
    references: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct Deferred {
    table: String,
    columns: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SelfReference {
    table: String,
    key: String,
    column: String,
}

#[derive(Deserialize)]
struct Contract {
    moves: Vec<TableMove>,
    /// Exports a later group replaces, by name, with the reason: the import passes them by (collect_lane
    /// import_ledger) and they stay where they are.
    #[serde(default, rename = "superseded")]
    _superseded: BTreeMap<String, String>,
}

static MOVES: LazyLock<Result<Vec<TableMove>, String>> = LazyLock::new(|| {
    serde_json::from_str::<Contract>(CONTRACT)
        .map(|contract| contract.moves)
        .map_err(|error| format!("config/table-moves.contract.json: {error}"))
});

/// Every group, each moved once. The host's read-only grant names exactly these tables.
///
/// # Errors
/// The contract compiled into this binary is not well formed.
pub(crate) fn moves() -> anyhow::Result<&'static [TableMove]> {
    MOVES
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// The role foundation-api (Dawneer's door) writes as.
const API_ROLE: &str = "foundation_api";

/// The group an export key names, if it names one.
///
/// # Errors
/// The contract compiled into this binary is not well formed.
pub(crate) fn named(name: &str) -> anyhow::Result<Option<&'static TableMove>> {
    Ok(moves()?.iter().find(|moved| moved.name == name))
}

impl TableMove {
    fn table_names(&self) -> Vec<&str> {
        self.tables
            .iter()
            .map(|(table, _)| table.as_str())
            .collect()
    }

    /// The tables whose writer moved: the host takes their write, the rest are copied.
    pub(crate) fn moved_tables(&self) -> Vec<&str> {
        self.table_names()
            .into_iter()
            .filter(|table| !self.copied.iter().any(|copied| copied == table))
            .collect()
    }

    fn key_of(&self, table: &str) -> anyhow::Result<&str> {
        self.tables
            .iter()
            .find(|(name, _)| name == table)
            .map(|(_, key)| key.as_str())
            .with_context(|| format!("{table} is not a table of the {} move", self.name))
    }

    /// The predicate the export selects `table`'s rows by, every set it names written out.
    pub(crate) fn predicate(&self, table: &str) -> anyhow::Result<String> {
        match self.rows.get(table) {
            Some(predicate) => self.expand(predicate, table),
            None => Ok("true".to_owned()),
        }
    }

    /// The expression the export writes `table`'s row as, every set it names written out.
    pub(crate) fn exported_as(&self, table: &str) -> anyhow::Result<String> {
        match self.exported_as.get(table) {
            Some(expression) => self.expand(expression, table),
            None => Ok("to_jsonb(t)".to_owned()),
        }
    }

    /// `text` with every set it names written out.
    fn expand(&self, text: &str, table: &str) -> anyhow::Result<String> {
        let mut text = text.to_owned();
        // A set names only sets before it, so as many passes as there are sets write every one out.
        for _ in 0..=self.sets.len() {
            for (name, query) in &self.sets {
                text = text.replace(&format!("{{{name}}}"), &format!("({query})"));
            }
        }
        ensure!(
            !text.contains('{'),
            "the {} move's rows of {table} name a set it does not declare",
            self.name
        );
        Ok(text)
    }

    /// `row` as the import first writes it: the deferred columns of the deferred table empty.
    fn first_write(&self, table: &str, mut row: JsonValue) -> JsonValue {
        if let (Some(deferred), Some(object)) = (&self.deferred, row.as_object_mut()) {
            if deferred.table == table {
                for column in &deferred.columns {
                    object.insert(column.clone(), JsonValue::Null);
                }
            }
        }
        row
    }
}

/// Writes the export of `moved`; returns its key when this call wrote it.
///
/// # Errors
/// foundation-api can still write one of its tables, or the tables cannot be read or the export written.
pub(crate) async fn export(
    pool: &PgPool,
    storage: &R2ObjectStorage,
    now: DateTime<Utc>,
    moved: &TableMove,
) -> anyhow::Result<Option<String>> {
    for (table, unused) in &moved.unused_references {
        let predicate = moved.predicate(table)?;
        for reference in unused {
            let filled = reference
                .columns
                .iter()
                .map(|column| format!("t.{column} IS NOT NULL"))
                .collect::<Vec<_>>()
                .join(" OR ");
            let count: i64 = sqlx::query_scalar(&format!(
                "SELECT count(*) FROM catalog.{table} t WHERE ({predicate}) AND ({filled})"
            ))
            .fetch_one(pool)
            .await
            .with_context(|| format!("failed to read catalog.{table}"))?;
            ensure!(
                count == 0,
                "{count} moved catalog.{table} rows fill {:?}, a reference into {} the {} move leaves empty ({}): \
                 nothing is exported",
                reference.columns,
                reference.references,
                moved.name,
                reference.reason
            );
        }
    }
    for table in moved.moved_tables() {
        // Constants of this file, written as the documentation's literals so the role resolves as a name.
        let writable: bool = sqlx::query_scalar(&format!(
            "SELECT has_table_privilege('{API_ROLE}', 'catalog.{table}', 'INSERT, UPDATE, DELETE, TRUNCATE')"
        ))
        .fetch_one(pool)
        .await
        .with_context(|| format!("failed to read the privileges on catalog.{table}"))?;
        ensure!(
            !writable,
            "{API_ROLE} can still write catalog.{table}: the host did not take the {} tables read-only \
             (infra/compose/moved-tables-read-only-here.sql), so nothing is exported",
            moved.name
        );
    }
    let mut rows = BTreeMap::new();
    let mut lines = Vec::new();
    for (table, key) in &moved.tables {
        let predicate = moved.predicate(table)?;
        let row = moved.exported_as(table)?;
        let read: Vec<JsonValue> = sqlx::query_scalar(&format!(
            "SELECT {row} FROM catalog.{table} t WHERE {predicate} ORDER BY t.{key}"
        ))
        .fetch_all(pool)
        .await
        .with_context(|| format!("failed to read catalog.{table}"))?;
        rows.insert(table.as_str(), u64::try_from(read.len())?);
        lines.extend(
            read.into_iter()
                .map(|row| json!({"table": table, "row": row})),
        );
    }
    let mut body = vec![json!({
        "schema_version": moved.schema,
        "decision": moved.decision,
        "source": moved.name,
        "created_at_utc": now.to_rfc3339(),
        "rows": rows,
    })];
    body.extend(lines);
    let key = format!(
        "{EXPORT_PREFIX}{}-{}{EXPORT_SUFFIX}",
        now.format("%Y-%m-%d"),
        moved.name
    );
    if !put_create_only(storage, &key, gzip(&body)?, "application/gzip").await? {
        return Ok(None);
    }
    println!(
        "table-move-export {}",
        json!({"move": moved.name, "key": key, "rows": rows})
    );
    Ok(Some(key))
}

/// Imports the export `bytes` of `moved` (read from `key`) into this ledger.
///
/// # Errors
/// The export is not well formed, or a row cannot be inserted; nothing is kept then.
pub(crate) async fn import(
    pool: &PgPool,
    key: &str,
    bytes: &[u8],
    moved: &TableMove,
) -> anyhow::Result<()> {
    let (header, rows) = parse_rows(bytes, &moved.schema, &moved.table_names())?;
    let mut inserted = BTreeMap::<&str, u64>::new();
    let mut tx = pool.begin().await?;
    for (name, value) in &moved.session {
        sqlx::query("SELECT set_config($1, $2, true)")
            .bind(name)
            .bind(value)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("failed to set {name}"))?;
    }
    if let Some(table) = &moved.once {
        let column = moved.key_of(table)?;
        let held: Vec<String> =
            sqlx::query_scalar(&format!("SELECT t.{column}::text FROM catalog.{table} t"))
                .fetch_all(&mut *tx)
                .await
                .with_context(|| format!("failed to read catalog.{table}"))?;
        if !held.is_empty() {
            let exported: BTreeSet<&str> = rows
                .iter()
                .filter(|(name, _)| name == table)
                .filter_map(|(_, row)| row[column].as_str())
                .collect();
            ensure!(
                held.iter().any(|id| exported.contains(id.as_str())),
                "catalog.{table} holds {} rows and none is the {} export's: this ledger began its own, so \
                 nothing is imported",
                held.len(),
                moved.name
            );
            println!(
                "table-move-import {}",
                json!({"move": moved.name, "key": key, "rows": header["rows"], "inserted": {}, "already": true})
            );
            return Ok(());
        }
    }
    let mut later = Vec::new();
    for (table, row) in in_import_order(moved, rows)? {
        let first = moved.first_write(table, row.clone());
        if first != row {
            later.push((table, row));
        }
        let done = sqlx::query(&format!(
            "INSERT INTO catalog.{table} SELECT * FROM jsonb_populate_record(NULL::catalog.{table}, $1) \
             ON CONFLICT DO NOTHING"
        ))
        .bind(&first)
        .execute(&mut *tx)
        .await
        .with_context(|| format!("failed to insert a catalog.{table} row"))?;
        *inserted.entry(table).or_default() += done.rows_affected();
    }
    if let Some(deferred) = &moved.deferred {
        let id = moved.key_of(&deferred.table)?;
        let columns = deferred.columns.join(", ");
        for (table, row) in later {
            sqlx::query(&format!(
                "UPDATE catalog.{table} AS t SET ({columns}) = \
                 (SELECT {columns} FROM jsonb_populate_record(NULL::catalog.{table}, $1)) \
                 WHERE t.{id} = (jsonb_populate_record(NULL::catalog.{table}, $1)).{id}"
            ))
            .bind(&row)
            .execute(&mut *tx)
            .await
            .with_context(|| {
                format!("failed to set the deferred columns of a catalog.{table} row")
            })?;
        }
    }
    tx.commit().await?;
    println!(
        "table-move-import {}",
        json!({"move": moved.name, "key": key, "rows": header["rows"], "inserted": inserted})
    );
    Ok(())
}

/// The rows table by table in the group's order, each row of a self-referencing table after the one it
/// references.
fn in_import_order(
    moved: &TableMove,
    rows: Vec<(String, JsonValue)>,
) -> anyhow::Result<Vec<(&str, JsonValue)>> {
    let mut by_table = BTreeMap::<String, Vec<JsonValue>>::new();
    for (table, row) in rows {
        by_table.entry(table).or_default().push(row);
    }
    let mut ordered = Vec::new();
    for table in moved.table_names() {
        let rows = by_table.remove(table).unwrap_or_default();
        let rows = match &moved.self_reference {
            Some(reference) if reference.table == table => {
                referenced_first(rows, &reference.key, &reference.column)?
            }
            _ => rows,
        };
        ordered.extend(rows.into_iter().map(|row| (table, row)));
    }
    Ok(ordered)
}

fn referenced_first(
    mut waiting: Vec<JsonValue>,
    key: &str,
    column: &str,
) -> anyhow::Result<Vec<JsonValue>> {
    let mut placed = BTreeSet::<String>::new();
    let mut ordered = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let (ready, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|row| {
            row[column]
                .as_str()
                .is_none_or(|referenced| placed.contains(referenced))
        });
        ensure!(
            !ready.is_empty(),
            "{} rows reference a {key} the export does not hold",
            rest.len()
        );
        placed.extend(
            ready
                .iter()
                .filter_map(|row| row[key].as_str().map(str::to_owned)),
        );
        ordered.extend(ready);
        waiting = rest;
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests;
