//! The daily collection in one run (`..._STATE_DIR`): what the host's collection script did
//! with three runs of this command and `code_go_kr_legal_dong.py` between them, minus the
//! pending-load handoff (root ADR-0143, ADR-0322 §2; the AWS lane, root ADR-0616 §7 overlap).
//!
//! 1. Ask the site's 변경기간 filter for the codes created or abolished from the window's first day
//!    (about 70 KB). The window is the one the last full run anchored (`accepted.json` `probe.since`)
//!    while it can still confirm the table, or else today on the site's calendar (KST) minus
//!    `lookback_days`.
//! 2. When the last full run anchored this same window, the site lists the same rows for it, and no
//!    full reconcile is owed (`full_reconcile_days`), record the confirmation and stop: `unchanged`.
//! 3. Otherwise fetch the full table in the same session, refuse a changed shape or a table that
//!    shrank past the acceptance gate's bound, and compare its rows with the accepted table's. The same rows
//!    record the confirmation and anchor this probe: `unchanged`. Other rows go to Bronze with their
//!    ledger row, and become the accepted table: `changed`.
//!
//! `accepted.json` is the host's file, in the host's format: the AWS lane starts from the copy the
//! host publishes (scripts/ops/collector-state-publish.sh), so the rows' digest is the host's
//! ([`rows_digest`]) and a key this run does not read (the host's `handoff`) is kept as it was. A
//! dry run (no `..._LIVE_WRITE=1`) commits nothing and accepts nothing.

use std::{future::Future, path::Path};

use anyhow::{ensure, Context};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, SecondsFormat, Utc};
use foundation_publisher_silver::legal_dong_code_snapshot_stage::{rows_digest, FullTableContract};
use serde_json::{json, Map, Value as JsonValue};

use super::{
    write_manifest, ChangedSinceProbe, CollectConfig, Fetched, ManifestObject, Session,
    SourceContract,
};

/// The state file, in the state directory.
const ACCEPTED: &str = "accepted.json";
/// The line the run's summary starts with (the host's is `legal-dong-code-stage-json`).
const SUMMARY: &str = "legal-dong-code-collect-json";
/// The site's calendar.
const KST_SECONDS: i32 = 9 * 3600;

/// `accepted.json`: the last accepted table and when a collection last confirmed it, kept whole.
pub(super) type Accepted = Map<String, JsonValue>;

/// What a run did, and the outcome word the lane reads (`foundation-job-outcome`).
#[derive(Debug)]
pub(super) struct Outcome {
    changed: bool,
    summary: JsonValue,
}

impl Outcome {
    pub(super) const fn word(&self) -> &'static str {
        if self.changed {
            "changed"
        } else {
            "unchanged"
        }
    }

    pub(super) fn summary_line(&self) -> String {
        format!("{SUMMARY} {}", self.summary)
    }
}

/// Runs the day's collection from the state in `state_dir`; `land` commits a changed table.
///
/// # Errors
/// A request fails, a response is not the table the contract describes, the table shrank past the
/// acceptance gate's bound, the landing fails, or the state cannot be read or written.
pub(super) async fn run<Land, Landed>(
    contract: &SourceContract,
    config: &CollectConfig,
    state_dir: &Path,
    now: DateTime<Utc>,
    land: Land,
) -> anyhow::Result<Outcome>
where
    Land: FnOnce(Fetched) -> Landed,
    Landed: Future<Output = anyhow::Result<ManifestObject>>,
{
    let window = contract
        .full_table
        .changed_since_probe
        .as_ref()
        .context("the contract's full_table has no changed_since_probe")?;
    let source = FullTableContract::compiled()?;
    std::fs::create_dir_all(state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;
    let accepted = read_accepted(state_dir)?;
    let at = now.to_rfc3339_opts(SecondsFormat::Micros, false);

    let since = probe_window(accepted.as_ref(), window, now)?;
    let mut session = Session::open(contract, config).await?;
    let probe_rows = source.parse(text(&session.post(Some(since)).await?)?)?;
    let anchor = json!({"since": since.to_string(), "digest": rows_digest(&probe_rows)});
    let mut summary = json!({
        "probe_since": anchor["since"],
        "probe_digest": anchor["digest"],
        "probe_row_count": probe_rows.len(),
    });
    let reason = match (
        accepted.as_ref(),
        probe_reason(accepted.as_ref(), &anchor, window, now)?,
    ) {
        (Some(held), None) => {
            let mut confirmed = held.clone();
            confirmed.insert("checked_at_utc".into(), json!(at));
            confirmed.insert("confirmed_by".into(), json!("probe"));
            write_accepted(state_dir, &confirmed)?;
            extend(
                &mut summary,
                json!({"status": "unchanged", "confirmed_by": "probe",
                "table_digest": held.get("table_digest"), "row_count": held.get("row_count")}),
            );
            return Ok(Outcome {
                changed: false,
                summary,
            });
        }
        (_, reason) => reason.unwrap_or("no accepted table"),
    };

    let table = session.post(None).await?;
    let rows = source.parse(text(&table)?)?;
    let previous = accepted
        .as_ref()
        .and_then(|held| held.get("row_count"))
        .and_then(JsonValue::as_u64);
    source.check_table_size(u64::try_from(rows.len())?, previous)?;
    let digest = rows_digest(&rows);
    extend(
        &mut summary,
        json!({"fetched_because": reason, "row_count": rows.len(),
        "table_digest": digest, "previous_row_count": previous}),
    );
    let confirmed = json!({"checked_at_utc": at, "confirmed_by": "full",
        "full_checked_at_utc": at, "probe": anchor});
    if let Some(held) = accepted
        .as_ref()
        .filter(|held| held.get("table_digest").and_then(JsonValue::as_str) == Some(&digest))
    {
        let mut state = held.clone();
        extend_map(&mut state, &confirmed);
        write_accepted(state_dir, &state)?;
        extend(
            &mut summary,
            json!({"status": "unchanged", "confirmed_by": "full"}),
        );
        return Ok(Outcome {
            changed: false,
            summary,
        });
    }

    let object = land(table).await?;
    write_manifest(config, contract, now, &object)?;
    extend(
        &mut summary,
        json!({"status": "changed", "table_object_key": object.object_key,
        "written": object.written}),
    );
    if object.written {
        let mut state = Map::new();
        state.insert("table_digest".into(), json!(digest));
        state.insert("row_count".into(), json!(rows.len()));
        state.insert("table_object_key".into(), json!(object.object_key));
        extend_map(&mut state, &confirmed);
        write_accepted(state_dir, &state)?;
    }
    Ok(Outcome {
        changed: true,
        summary,
    })
}

/// The response as the parser reads it: UTF-8, as the host's job decodes it.
fn text(fetched: &Fetched) -> anyhow::Result<&str> {
    std::str::from_utf8(&fetched.bytes)
        .with_context(|| format!("the {} response is not UTF-8", fetched.provider_file_name))
}

fn extend(summary: &mut JsonValue, more: JsonValue) {
    if let (Some(summary), JsonValue::Object(more)) = (summary.as_object_mut(), more) {
        summary.extend(more);
    }
}

fn extend_map(state: &mut Accepted, more: &JsonValue) {
    if let Some(more) = more.as_object() {
        state.extend(more.clone());
    }
}

/// `accepted.json` of `state_dir`, or none before the first accepted table.
pub(super) fn read_accepted(state_dir: &Path) -> anyhow::Result<Option<Accepted>> {
    let path = state_dir.join(ACCEPTED);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let value: JsonValue =
        serde_json::from_str(&text).with_context(|| format!("{} is not JSON", path.display()))?;
    match value {
        JsonValue::Object(accepted) => Ok(Some(accepted)),
        _ => anyhow::bail!("{} is not a JSON object", path.display()),
    }
}

/// Replaces `accepted.json` in one rename.
fn write_accepted(state_dir: &Path, accepted: &Accepted) -> anyhow::Result<()> {
    let path = state_dir.join(ACCEPTED);
    let staging = state_dir.join(format!(".{ACCEPTED}.tmp"));
    let mut text = serde_json::to_string_pretty(accepted)?;
    text.push('\n');
    std::fs::write(&staging, text)
        .with_context(|| format!("failed to write {}", staging.display()))?;
    std::fs::rename(&staging, &path)
        .with_context(|| format!("failed to replace {}", path.display()))
}

/// When a full run last confirmed the table (`full_checked_at_utc`), if one did.
fn full_checked_at(accepted: &Accepted) -> anyhow::Result<Option<DateTime<Utc>>> {
    accepted
        .get("full_checked_at_utc")
        .and_then(JsonValue::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| {
            DateTime::parse_from_rfc3339(text)
                .map(|at| at.with_timezone(&Utc))
                .with_context(|| format!("accepted.json full_checked_at_utc {text:?} is no time"))
        })
        .transpose()
}

/// Whether the full table is owed whatever the probe says: no full run confirmed it within
/// `full_reconcile_days` (a run before the probe existed recorded none).
pub(super) fn full_reconcile_due(
    accepted: &Accepted,
    window: &ChangedSinceProbe,
    now: DateTime<Utc>,
) -> anyhow::Result<bool> {
    Ok(full_checked_at(accepted)?
        .is_none_or(|full| now - full >= Duration::days(window.full_reconcile_days)))
}

/// The first day this run's probe asks about: the anchored window while it can still confirm the
/// table (a full run anchored it, no full run is owed, and it is not more than `full_reconcile_days`
/// older than a fresh one), else a fresh one, today on the site's calendar minus `lookback_days`.
pub(super) fn probe_window(
    accepted: Option<&Accepted>,
    window: &ChangedSinceProbe,
    now: DateTime<Utc>,
) -> anyhow::Result<NaiveDate> {
    let kst = FixedOffset::east_opt(KST_SECONDS).context("the KST offset")?;
    let fresh = now.with_timezone(&kst).date_naive() - Duration::days(window.lookback_days);
    let Some(accepted) = accepted else {
        return Ok(fresh);
    };
    let anchored = accepted
        .get("probe")
        .and_then(|probe| probe.get("since"))
        .and_then(JsonValue::as_str)
        .filter(|since| !since.is_empty());
    if let Some(since) = anchored {
        if !full_reconcile_due(accepted, window, now)? {
            let since = NaiveDate::parse_from_str(since, "%Y-%m-%d")
                .with_context(|| format!("accepted.json probe.since {since:?} is no day"))?;
            if (fresh - since).num_days() <= window.full_reconcile_days {
                return Ok(since);
            }
        }
    }
    Ok(fresh)
}

/// Why the probe alone cannot confirm the accepted table, or `None` when it can: the last full run
/// anchored this same window, the site lists the same rows for it, and no full reconcile is owed.
pub(super) fn probe_reason(
    accepted: Option<&Accepted>,
    anchor: &JsonValue,
    window: &ChangedSinceProbe,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<&'static str>> {
    let Some(accepted) = accepted else {
        return Ok(Some("no accepted table"));
    };
    let held = accepted
        .get("probe")
        .and_then(JsonValue::as_object)
        .filter(|held| !held.is_empty());
    let Some(held) = held else {
        return Ok(Some("no anchored window"));
    };
    if held.get("since") != anchor.get("since") {
        return Ok(Some("window moved"));
    }
    if held.get("digest") != anchor.get("digest") {
        return Ok(Some("the site lists other changes"));
    }
    if full_reconcile_due(accepted, window, now)? {
        return Ok(Some("full reconcile due"));
    }
    ensure!(
        accepted
            .get("table_digest")
            .and_then(JsonValue::as_str)
            .is_some(),
        "accepted.json anchors a window but names no table_digest"
    );
    Ok(None)
}

#[cfg(test)]
mod tests;
