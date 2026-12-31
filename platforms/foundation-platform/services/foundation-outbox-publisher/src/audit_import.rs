//! Appends to the audit chain the changes made outside Foundation.
//!
//! The import asset (orchestration/foundation_dagster/audit.py) reads CloudTrail's record of changes (source `aws`) and
//! the merged pull requests and deploys the audit-events workflow wrote (`github`, `deploy`), and hands them over as one
//! JSON object: `events`, each in the columns `audit.append` takes, and `cursors`, each source's place to show in the
//! console. The file names no other source, and no action, actor kind, result or applied-via kind the contract does not
//! list: such a file is refused before a row of it is written.
//!
//! The rows go through `audit.append` as `foundation_audit_importer`, so the database itself refuses a source the
//! importer may not write (the console's `dawneer`). Each source's rows are written in batches of 50, the last with its
//! cursor, so a stopped run keeps what it committed and the next one goes on. A row read twice is one row:
//! `(source, source_event_id)` is unique and a second append writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::settings;
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const DEFAULT_CONTRACT: &str = "config/audit-events.contract.json";
/// The sources a file may carry, in the order they are appended.
const SOURCES: [&str; 3] = ["aws", "github", "deploy"];
/// Rows per transaction: a short transaction holds back only its own rows from a digest.
const BATCH: usize = 50;
/// The name space of the change ids of pull requests made outside the console.
const CHANGE_NAMESPACE: Uuid = Uuid::from_u128(0x6f1c_7f3a_0569_5a5a_8c1e_5c2e_6a1d_0569);

/// The change id of a pull request: one per PR, whoever made it.
fn pull_request_change(number: u64) -> Uuid {
    Uuid::new_v5(&CHANGE_NAMESPACE, format!("pr:{number}").as_bytes())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEvent {
    source: String,
    source_event_id: String,
    occurred_at: DateTime<Utc>,
    action: String,
    actor_kind: String,
    actor_external: Option<String>,
    object_type: String,
    object_id: String,
    after: Option<Value>,
    applied_via_kind: String,
    applied_via_ref: String,
    result: String,
    error: Option<String>,
    /// The pull request the event belongs to: its change id is that PR's.
    pull_request: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventsFile {
    events: Vec<FileEvent>,
    cursors: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Contract {
    actions: Vec<ContractAction>,
    actor_kinds: BTreeSet<String>,
    results: BTreeSet<String>,
    applied_via_kinds: BTreeSet<String>,
}

#[derive(Deserialize)]
struct ContractAction {
    action: String,
}

/// The words config/audit-events.contract.json allows in the chain; the migration's CHECKs spell the
/// same lists (orchestration/tests/test_audit_events_contract.py).
struct Vocabulary {
    actions: BTreeSet<String>,
    actor_kinds: BTreeSet<String>,
    results: BTreeSet<String>,
    applied_via_kinds: BTreeSet<String>,
}

fn vocabulary(path: &Path) -> anyhow::Result<Vocabulary> {
    let contract: Contract = serde_json::from_str(
        &std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
    )?;
    Ok(Vocabulary {
        actions: contract
            .actions
            .into_iter()
            .map(|entry| entry.action)
            .collect(),
        actor_kinds: contract.actor_kinds,
        results: contract.results,
        applied_via_kinds: contract.applied_via_kinds,
    })
}

/// Refuses a file that names what the importer may not write or the contract does not list.
fn check(file: &EventsFile, vocabulary: &Vocabulary) -> anyhow::Result<()> {
    let sources = file.events.iter().map(|event| &event.source);
    for source in sources.chain(file.cursors.keys()) {
        ensure!(
            SOURCES.contains(&source.as_str()),
            "the events file names the source {source:?}, which it may not"
        );
    }
    for event in &file.events {
        for (what, word, listed) in [
            ("action", &event.action, &vocabulary.actions),
            ("actor kind", &event.actor_kind, &vocabulary.actor_kinds),
            ("result", &event.result, &vocabulary.results),
            (
                "applied-via kind",
                &event.applied_via_kind,
                &vocabulary.applied_via_kinds,
            ),
        ] {
            ensure!(
                listed.contains(word),
                "{} names the {what} {word:?}, which config/audit-events.contract.json does not list",
                event.source_event_id
            );
        }
    }
    Ok(())
}

/// Appends `events`, with their source's cursor when they are its last; how many were new.
async fn append_batch(
    conn: &mut PgConnection,
    events: &[&FileEvent],
    cursor: Option<(&str, &str)>,
) -> anyhow::Result<u64> {
    let mut tx = conn.begin().await?;
    let mut appended = 0;
    for event in events {
        let seq: Option<i64> = sqlx::query_scalar(
            "SELECT audit.append($1, $2, $3, $4, $5, 'execute', $6, NULL, NULL, $7, false, NULL,
                                 $8, $9, NULL, $10, NULL, $11, $12, $13, left($14, 1000), $15)",
        )
        .bind(Uuid::new_v4())
        .bind(event.occurred_at)
        .bind(&event.source)
        .bind(&event.source_event_id)
        .bind(&event.action)
        .bind(&event.actor_kind)
        .bind(&event.actor_external)
        .bind(&event.object_type)
        .bind(&event.object_id)
        .bind(&event.after)
        .bind(&event.applied_via_kind)
        .bind(&event.applied_via_ref)
        .bind(&event.result)
        .bind(&event.error)
        .bind(event.pull_request.map(pull_request_change))
        .fetch_one(&mut *tx)
        .await
        .with_context(|| format!("appending {}", event.source_event_id))?;
        appended += u64::from(seq.is_some());
    }
    if let Some((source, cursor)) = cursor {
        sqlx::query("SELECT audit.advance_cursor($1, $2, 'running')")
            .bind(source)
            .bind(cursor)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(appended)
}

/// Appends the file's events, each source with its cursor; the number of new rows.
async fn append(conn: &mut PgConnection, file: &EventsFile) -> anyhow::Result<u64> {
    let mut appended = 0;
    for source in SOURCES {
        let events: Vec<&FileEvent> = file
            .events
            .iter()
            .filter(|event| event.source == source)
            .collect();
        let cursor = file
            .cursors
            .get(source)
            .map(|cursor| (source, cursor.as_str()));
        let batches = events.chunks(BATCH).len().max(1);
        for batch in 0..batches {
            let rest = &events[batch * BATCH..];
            let last = batch + 1 == batches;
            appended += append_batch(
                conn,
                &rest[..rest.len().min(BATCH)],
                cursor.filter(|_| last),
            )
            .await?;
        }
    }
    Ok(appended)
}

pub async fn run() -> anyhow::Result<()> {
    let contract = settings::one("FOUNDATION_AUDIT_EVENTS_CONTRACT")?
        .unwrap_or_else(|| DEFAULT_CONTRACT.to_owned());
    let path = settings::required("FOUNDATION_AUDIT_EVENTS_FILE")?;
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?;
    let file: EventsFile =
        serde_json::from_str(&text).with_context(|| format!("{path} is not an events file"))?;
    check(&file, &vocabulary(Path::new(&contract))?)?;
    let mut conn = PgConnection::connect(&settings::required("DATABASE_URL")?).await?;
    let chained = chain_service_events(&mut conn).await?;
    let appended = chained + append(&mut conn, &file).await?;
    finish(&mut conn, appended).await
}

/// Takes every unchained audit event of the listing and member services into the chain, a batch per call of
/// `audit.chain_service_events` (which reads their tables; the importer holds no right on them).
async fn chain_service_events(conn: &mut PgConnection) -> anyhow::Result<u64> {
    let batch = i32::try_from(BATCH)?;
    let mut appended = 0;
    loop {
        let (taken, added): (i64, i64) =
            sqlx::query_as("SELECT taken, appended FROM audit.chain_service_events($1)")
                .bind(batch)
                .fetch_one(&mut *conn)
                .await
                .context("failed to chain the services' audit events")?;
        appended += u64::try_from(added)?;
        // Each table gives at most a batch; fewer than a batch from both means both are drained.
        if taken < i64::from(batch) {
            return Ok(appended);
        }
    }
}

/// The check every import ends with, and its one line.
async fn finish(conn: &mut PgConnection, appended: u64) -> anyhow::Result<()> {
    // A row no witnessed digest has covered for two hours: the hourly witness stopped. This job says
    // so, because the stopped job cannot. Only rows the newest witnessed snapshot may not see are
    // read (`txid >= xmin`, on the txid index), never the whole record.
    let unwitnessed: i64 = sqlx::query_scalar(
        "WITH w AS (SELECT d.to_snapshot AS snap FROM audit.digest d
                    JOIN audit.digest_witness USING (digest_no) ORDER BY d.digest_no DESC LIMIT 1)
         SELECT count(*) FROM audit.event e LEFT JOIN w ON true
         WHERE (w.snap IS NULL OR (e.txid >= pg_snapshot_xmin(w.snap)
                                   AND NOT pg_visible_in_snapshot(e.txid, w.snap)))
           AND e.recorded_at < now() - interval '2 hours'",
    )
    .fetch_one(&mut *conn)
    .await?;
    if unwitnessed > 0 {
        bail!("{unwitnessed} audit rows have waited more than two hours for a witnessed digest; see audit/digest");
    }

    if appended > 0 {
        println!("audit-import changed appended={appended}");
    } else {
        println!("audit-import unchanged appended=0");
    }
    Ok(())
}

#[cfg(test)]
#[path = "audit_import_tests.rs"]
mod tests;
