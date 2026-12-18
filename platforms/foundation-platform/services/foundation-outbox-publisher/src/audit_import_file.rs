//! The AWS sources of the audit chain (root ADR-0642 §2), handed over as one file.
//!
//! The AWS import asset reads CloudTrail's record of changes (source `aws`) and the merged pull
//! requests and deploys the audit-events workflow wrote (`github`, `deploy`), and writes them as one
//! JSON object: `events`, each in the columns `audit.append` takes, and `cursors`, each source's
//! place to show in the console. The importer appends each source's events with its cursor in the
//! last batch, as it does the host's (audit_import.rs). The file names no other source: the
//! database would refuse it anyway (`audit.source`), and the importer refuses it first; and no
//! action, actor kind, result or applied-via kind the contract does not list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Context};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;

use crate::audit_import::{append_all, pull_request_change, Imported, Vocabulary};

/// The sources a file may carry, in the order they are appended.
pub(crate) const FILE_SOURCES: [&str; 3] = ["aws", "github", "deploy"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileEvent {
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
    /// The pull request the event belongs to: its change id is that PR's (ADR-0569 §2).
    pull_request: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventsFile {
    events: Vec<FileEvent>,
    cursors: BTreeMap<String, String>,
}

fn one_of(value: &str, allowed: &[&'static str], what: &str) -> anyhow::Result<&'static str> {
    allowed
        .iter()
        .copied()
        .find(|known| *known == value)
        .with_context(|| format!("the events file names {what} {value:?}, which it may not"))
}

fn listed(value: String, listed: &BTreeSet<String>, what: &str) -> anyhow::Result<String> {
    if listed.contains(&value) {
        Ok(value)
    } else {
        bail!("the events file names {what} {value:?}, which config/audit-events.contract.json does not list")
    }
}

/// Each source's events, in the file's order, and each source's cursor.
pub(crate) type BySource = (
    BTreeMap<&'static str, Vec<Imported>>,
    BTreeMap<&'static str, String>,
);

pub(crate) fn imported(file: EventsFile, vocabulary: &Vocabulary) -> anyhow::Result<BySource> {
    let mut events: BTreeMap<&'static str, Vec<Imported>> = BTreeMap::new();
    for event in file.events {
        let source = one_of(&event.source, &FILE_SOURCES, "the source")?;
        if !vocabulary.actions.contains(&event.action) {
            bail!(
                "{} names the action {:?}, which config/audit-events.contract.json does not list",
                event.source_event_id,
                event.action
            );
        }
        events.entry(source).or_default().push(Imported {
            source,
            source_event_id: event.source_event_id,
            occurred_at: event.occurred_at,
            action: event.action,
            actor_kind: listed(event.actor_kind, &vocabulary.actor_kinds, "the actor kind")?,
            actor_external: event.actor_external,
            object_type: event.object_type,
            object_id: event.object_id,
            after: event.after,
            applied_via: (
                listed(
                    event.applied_via_kind,
                    &vocabulary.applied_via_kinds,
                    "the applied-via kind",
                )?,
                event.applied_via_ref,
            ),
            result: listed(event.result, &vocabulary.results, "the result")?,
            error: event.error.map(|error| error.chars().take(1000).collect()),
            change_id: event.pull_request.map(pull_request_change),
        });
    }
    let mut cursors = BTreeMap::new();
    for (source, cursor) in file.cursors {
        cursors.insert(one_of(&source, &FILE_SOURCES, "a cursor of")?, cursor);
    }
    Ok((events, cursors))
}

pub(crate) fn read(path: &Path) -> anyhow::Result<EventsFile> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not an events file", path.display()))
}

/// Appends the file's events, each source with its cursor; the number of new rows.
pub(crate) async fn append_file(
    conn: &mut PgConnection,
    path: &Path,
    vocabulary: &Vocabulary,
) -> anyhow::Result<u64> {
    let (mut events, cursors) = imported(read(path)?, vocabulary)?;
    let mut appended = 0;
    for source in FILE_SOURCES {
        let these = events.remove(source).unwrap_or_default();
        let cursor = cursors
            .get(source)
            .map(|cursor| (source, cursor.as_str(), "running"));
        if these.is_empty() && cursor.is_none() {
            continue;
        }
        appended += append_all(conn, &these, cursor).await?;
    }
    Ok(appended)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{imported, EventsFile};
    use crate::audit_import::{pull_request_change, vocabulary, Vocabulary};

    // Read at run time from the package directory cargo runs tests in: no compile-time read.
    fn contract() -> Vocabulary {
        vocabulary(Path::new("../../config/audit-events.contract.json"))
            .expect("the audit events contract")
    }

    fn event(source: &str, action: &str) -> serde_json::Value {
        json!({
            "source": source, "source_event_id": format!("{source}:1"),
            "occurred_at": "2026-12-08T00:00:00Z", "action": action, "actor_kind": "staff",
            "actor_external": "aws-sso:99999999-9999", "object_type": "aws_resource",
            "object_id": "synthetic", "after": null, "applied_via_kind": "api",
            "applied_via_ref": "synthetic", "result": "succeeded", "error": null,
            "pull_request": 99999
        })
    }

    fn file(value: serde_json::Value) -> EventsFile {
        serde_json::from_value(value).expect("an events file")
    }

    // A file's sources are the importer's own (SSOT 31): the contract's writers name them, so a source added to the
    // file and not to the contract (or written by another role) fails here, not at the database's refusal.
    #[test]
    fn every_file_source_is_one_the_contract_lets_the_importer_write() -> anyhow::Result<()> {
        let contract: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
            "../../config/audit-events.contract.json",
        )?)?;
        let importer: Vec<&str> = contract["writers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|writer| writer["writer_role"] == "foundation_audit_importer")
            .filter_map(|writer| writer["source"].as_str())
            .collect();
        for source in super::FILE_SOURCES {
            assert!(
                importer.contains(&source),
                "{source} is no importer source of the contract"
            );
        }
        Ok(())
    }

    #[test]
    fn each_source_keeps_its_events_and_its_cursor() -> anyhow::Result<()> {
        let (events, cursors) = imported(
            file(json!({
                "events": [event("aws", "aws.change"), event("deploy", "deploy.succeeded")],
                "cursors": {"aws": "2026-12-08T00:00:00Z"}
            })),
            &contract(),
        )?;
        assert_eq!(events["aws"].len(), 1);
        assert_eq!(
            events["deploy"][0].change_id,
            Some(pull_request_change(99999))
        );
        assert_eq!(cursors["aws"], "2026-12-08T00:00:00Z");
        assert!(!cursors.contains_key("deploy"));
        Ok(())
    }

    #[test]
    fn a_word_the_contract_does_not_list_is_refused() {
        for (source, action) in [("dawneer", "aws.change"), ("aws", "aws.unlisted")] {
            let refused = imported(
                file(json!({"events": [event(source, action)], "cursors": {}})),
                &contract(),
            );
            assert!(refused.is_err(), "{source} {action}");
        }
        for (field, value) in [
            ("actor_kind", "robot"),
            ("result", "maybe"),
            ("applied_via_kind", "email"),
        ] {
            let mut unlisted = event("aws", "aws.change");
            unlisted[field] = json!(value);
            let refused = imported(
                file(json!({"events": [unlisted], "cursors": {}})),
                &contract(),
            );
            assert!(refused.is_err(), "{field} {value}");
        }
        let cursor = imported(
            file(json!({"events": [], "cursors": {"host_command": "x"}})),
            &contract(),
        );
        assert!(cursor.is_err());
    }

    #[test]
    fn a_field_the_importer_does_not_know_is_refused() {
        let mut value = event("aws", "aws.change");
        value["unknown"] = json!(1);
        assert!(
            serde_json::from_value::<EventsFile>(json!({"events": [value], "cursors": {}}))
                .is_err()
        );
    }
}
