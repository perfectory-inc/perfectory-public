//! The Dagster Pipes messages the publisher writes: one module, so every command reports in the
//! protocol's one shape (root ADR-0615 §7 "Pipes 줄", ADR-0616 §2-1, §3, §6).
//!
//! A message is one JSON line (`{"__dagster_pipes_version", "method", "params"}`, the protocol's
//! envelope, version 0.1 in Dagster 1.13.27). A check message names its severity, as Dagster's
//! handler requires; a materialization names a null data version. Each metadata entry is
//! `{"raw_value", "type": "__infer__"}`, as the Python `dagster-pipes` writes a plain value.
//!
//! Two channels:
//! - Under Dagster's `PipesSubprocessClient` (the AWS lanes) the process has `DAGSTER_PIPES_MESSAGES`
//!   (base64 of zlib-compressed JSON naming the file to append to) and `DAGSTER_PIPES_CONTEXT` (the
//!   file of the run's context: its asset keys and the client's extras). Messages go to that file,
//!   the first after an `opened`, the last followed by `closed`.
//! - Elsewhere (the host's units) there is no session: the host's readers take these lines and the
//!   two plain lines below from stdout (`systemd_pipes.py`, `court_auction_lane.py`, `job_specs.py`).
//!
//! A command's outcome and its not-ready go through [`outcome`] and [`not_ready`] only (the semgrep
//! rule `job-outcome-goes-through-pipes` refuses another printer). They print the host's line
//! (`foundation-job-outcome <word>`, `foundation-job-not-ready <what>`, read until the host retires)
//! and, under a session, report the lane's checks (the extras `ready_check` and `done_check` on
//! `check_asset_key`) and, for a run that read to the end, a materialization of each of the run's
//! assets with the run's summary as metadata. Every such run materializes (Dagster Pipes wants every
//! output of the step); the step gives each its data version, which changes only when the run wrote
//! (root ADR-0616 §6, 2026-12-02 addendum).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use base64::Engine as _;
use foundation_shared_kernel::settings;
use serde_json::{json, Map, Value};

/// The protocol version the lines say.
pub const PROTOCOL_VERSION: &str = "0.1";

/// The bootstrap variable naming where messages go.
const MESSAGES_ENV: &str = "DAGSTER_PIPES_MESSAGES";
/// The bootstrap variable naming the run's context.
const CONTEXT_ENV: &str = "DAGSTER_PIPES_CONTEXT";
/// The bootstrap variables, which a run's child command must not see.
///
/// Only the run reports: a child's outcome would close the run's session
/// (`lineage_stewardship_lane`).
pub const BOOTSTRAP_ENV: [&str; 2] = [MESSAGES_ENV, CONTEXT_ENV];

/// The outcome words that read the source or load to the end (the host's `job_specs.job_outcome`):
/// the done check passes and the run materializes its assets.
const PASSING_OUTCOMES: [&str; 4] = ["changed", "unchanged", "waiting", "skipped"];

/// A check's severity, as Dagster's `AssetCheckSeverity` spells it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    /// Shown, does not fail the run.
    Warn,
    /// Fails a blocking check's run.
    Error,
}

impl Severity {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// The code location's asset key of the Iceberg table `table` (`gold.x` -> `iceberg/gold/x`).
#[must_use]
pub fn asset_key(table: &str) -> String {
    format!("iceberg/{}", table.replace('.', "/"))
}

fn envelope(method: &str, params: Value) -> Value {
    json!({"__dagster_pipes_version": PROTOCOL_VERSION, "method": method, "params": params})
}

fn metadata(entries: impl IntoIterator<Item = (String, Value)>) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(name, value)| (name, json!({"raw_value": value, "type": "__infer__"})))
        .collect()
}

/// The `report_asset_check` message of `check` on the asset `asset_key`, with `metadata`.
pub fn asset_check(
    asset_key: &str,
    check: &str,
    passed: bool,
    severity: Severity,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> Value {
    envelope(
        "report_asset_check",
        json!({
            "asset_key": asset_key,
            "check_name": check,
            "passed": passed,
            "severity": severity.as_str(),
            "metadata": metadata(entries),
        }),
    )
}

/// The done check of a command's outcome: passed for a word that read to the end, failed with
/// severity WARN when that run also carries a warning, failed with severity ERROR for any other
/// word.
pub fn done_check(
    asset_key: &str,
    check: &str,
    read_to_the_end: bool,
    warned: bool,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> Value {
    let (passed, severity) = match (read_to_the_end, warned) {
        (true, false) => (true, Severity::Error),
        (true, true) => (false, Severity::Warn),
        (false, _) => (false, Severity::Error),
    };
    asset_check(asset_key, check, passed, severity, entries)
}

/// The check message of an acceptance gate's verdict on `table` (root ADR-0647, addendum 2026-12-09
/// on stage 5): the check named by the gate's id on the table's asset, passed or not, with
/// `entries` (what was measured, the bound) as its metadata and the gate's severity: ERROR for a
/// gate that refuses, WARN for one that only shows.
///
/// # Errors
/// Returns an error when the list does not declare `gate`, or does not name `table` for it: the
/// code locations declare a gate's check only on the tables the list names, so a verdict on another
/// would show nowhere.
pub fn gate_check(
    gate: &str,
    table: &str,
    passed: bool,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> anyhow::Result<Value> {
    anyhow::ensure!(
        crate::acceptance_gates::judges(gate, table)?,
        "the acceptance gate {gate} judged {table}, which the gate list does not name for it \
         (implementation.tables)"
    );
    let severity = if crate::acceptance_gates::refuses(gate)? {
        Severity::Error
    } else {
        Severity::Warn
    };
    Ok(asset_check(
        &asset_key(table),
        gate,
        passed,
        severity,
        entries,
    ))
}

/// Reports an acceptance gate's verdict on `table` ([`gate_check`]) where the gate is judged,
/// passed or refused, before the refusal ends the run: under a session the code location shows it
/// as the table's check, and a refusal fails that check. A run that judges the gate on the table
/// more than once reports one result: its first refusal, at once, else its last pass, with the
/// outcome ([`outcome`]). Without a session (the host) nothing is written, and the refusal's error
/// names the gate.
///
/// # Errors
/// As [`gate_check`].
pub fn gate_verdict(
    gate: &str,
    table: &str,
    passed: bool,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> anyhow::Result<()> {
    let message = gate_check(gate, table, passed, entries)?;
    if let Some(session) = session() {
        session.gate((gate.to_owned(), table.to_owned()), passed, message);
    }
    Ok(())
}

/// The `report_asset_materialization` message of the asset `asset_key`, with `metadata`.
pub fn materialization(
    asset_key: &str,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> Value {
    envelope(
        "report_asset_materialization",
        json!({"asset_key": asset_key, "metadata": metadata(entries), "data_version": null}),
    )
}

/// The materialization of `key` with the run's `entries`, then what the run measured of `key` alone.
fn measured_materialization(
    key: &str,
    entries: impl IntoIterator<Item = (String, Value)>,
    measured: &BTreeMap<String, Map<String, Value>>,
) -> Value {
    let own = measured
        .get(key)
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), value.clone()));
    materialization(key, entries.into_iter().chain(own))
}

/// A Pipes session: the messages file, and the run's asset keys and extras.
#[derive(Debug)]
struct Session {
    /// The messages file, whether `opened` was written, and whether the command reported itself not ready.
    messages: Mutex<(File, bool, bool)>,
    asset_keys: Vec<String>,
    extras: Map<String, Value>,
    /// The acceptance gates' verdicts ([`gate_verdict`]).
    gates: Mutex<GateVerdicts>,
}

/// Dagster takes one result per check of a step, and a run may judge a gate on a table more than
/// once (a 시도 at a time, a file at a time): the first refusal is the check's result, written at
/// once since the run ends on it; else the last pass, written with the run's outcome.
#[derive(Debug, Default)]
struct GateVerdicts {
    /// The (gate, table) checks written.
    written: BTreeSet<(String, String)>,
    /// The passes not yet written, by (gate, table).
    passes: BTreeMap<(String, String), Value>,
}

/// `base64(zlib(json))`, the encoding of a bootstrap variable.
fn decode_param(raw: &str) -> Option<Value> {
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(raw.trim())
        .ok()?;
    let mut json = String::new();
    flate2::read::ZlibDecoder::new(compressed.as_slice())
        .read_to_string(&mut json)
        .ok()?;
    serde_json::from_str(&json).ok()
}

impl Session {
    /// The session the process was started in; none without the bootstrap variables.
    fn from_environment() -> Option<Self> {
        let messages = decode_param(&settings::one(MESSAGES_ENV).ok()??)?;
        let path = PathBuf::from(messages.get("path")?.as_str()?);
        let context = settings::one(CONTEXT_ENV)
            .ok()
            .flatten()
            .and_then(|raw| decode_param(&raw))
            .and_then(|params| match params.get("path").and_then(Value::as_str) {
                Some(file) => serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok(),
                None => params.get("data").cloned(),
            })
            .unwrap_or(Value::Null);
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .ok()?;
        Some(Self {
            messages: Mutex::new((file, false, false)),
            gates: Mutex::default(),
            asset_keys: context["asset_keys"]
                .as_array()
                .map(|keys| {
                    keys.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            extras: context["extras"].as_object().cloned().unwrap_or_default(),
        })
    }

    fn extra(&self, name: &str) -> Option<&str> {
        self.extras.get(name).and_then(Value::as_str)
    }

    /// Appends `message`, after the session's `opened`. A write that fails is not the command's
    /// failure: Dagster then says it received no message, and the host's line still stands.
    fn write(&self, message: &Value) {
        let mut guard = self.messages.lock().unwrap_or_else(PoisonError::into_inner);
        let (file, opened, _) = &mut *guard;
        if !*opened {
            let _ = writeln!(file, "{}", envelope("opened", json!({"extras": {}})));
            *opened = true;
        }
        let _ = writeln!(file, "{message}");
        let _ = file.flush();
    }

    fn close(&self) {
        self.write(&envelope("closed", json!({})));
    }

    /// Writes a refusal of a (gate, table) not yet written; keeps a pass for the outcome.
    fn gate(&self, key: (String, String), passed: bool, message: Value) {
        let refused = {
            let mut verdicts = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
            if verdicts.written.contains(&key) {
                return;
            }
            if passed {
                verdicts.passes.insert(key, message);
                return;
            }
            verdicts.passes.remove(&key);
            verdicts.written.insert(key);
            message
        };
        self.write(&refused);
    }

    /// Writes the passes no refusal replaced, each check's one result.
    fn write_gate_passes(&self) {
        let passes = {
            let mut verdicts = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
            let passes = std::mem::take(&mut verdicts.passes);
            verdicts.written.extend(passes.keys().cloned());
            passes
        };
        for message in passes.into_values() {
            self.write(&message);
        }
    }

    fn mark_not_ready(&self) {
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .2 = true;
    }

    fn was_not_ready(&self) -> bool {
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .2
    }
}

/// Whether the command runs under a Dagster Pipes session (on AWS); on the host it does not.
#[must_use]
pub fn under_session() -> bool {
    session().is_some()
}

fn session() -> Option<&'static Session> {
    static SESSION: OnceLock<Option<Session>> = OnceLock::new();
    SESSION.get_or_init(Session::from_environment).as_ref()
}

/// The command's outcome (`changed`, `unchanged`, `waiting`, `skipped`, or a word a lane refuses).
///
/// The host's line, and under a session the done check (passed for a word that read to the end;
/// none after [`not_ready`], whose run read nothing), a materialization of each of the run's assets
/// for a word that read to the end, both with `summary`, then `closed`: the outcome is a command's
/// last report.
pub fn outcome(word: &str, summary: Option<&Value>) {
    outcome_warned(word, summary, None);
}

/// [`outcome`], with what an operator should see of a run that still read to the end: an API that
/// was unreachable for the run, say (root ADR-0629, addendum 2026-12-02). The word stands; under a
/// session the done check fails with severity WARN and names `warning` ([`done_check`]), which
/// Dagster shows and alerts on as any warning. Without a session the warning is only in `summary`.
pub fn outcome_warned(word: &str, summary: Option<&Value>, warning: Option<&str>) {
    report_outcome(word, summary, warning, &BTreeMap::new());
}

/// [`outcome`], with what the run measured of each asset it materializes, on that asset's
/// materialization alone: `measured` maps an asset key ([`asset_key`]) to its entries. A number
/// there is one Dagster plots run by run: the bytes a Silver refresh wrote to each table
/// (`r2_bytes_written`, W121g).
pub fn outcome_measured(
    word: &str,
    summary: Option<&Value>,
    measured: &BTreeMap<String, Map<String, Value>>,
) {
    report_outcome(word, summary, None, measured);
}

fn report_outcome(
    word: &str,
    summary: Option<&Value>,
    warning: Option<&str>,
    measured: &BTreeMap<String, Map<String, Value>>,
) {
    println!("foundation-job-outcome {word}");
    let Some(session) = session() else {
        return;
    };
    let entries = || {
        std::iter::once(("outcome".to_owned(), json!(word)))
            .chain(summary.map(|summary| ("summary".to_owned(), summary.clone())))
            .chain(warning.map(|warning| ("warning".to_owned(), json!(warning))))
    };
    let read_to_the_end = PASSING_OUTCOMES.contains(&word);
    session.write_gate_passes();
    if let (Some(asset), Some(done), false) = (
        session.extra("check_asset_key"),
        session.extra("done_check"),
        session.was_not_ready(),
    ) {
        session.write(&done_check(
            asset,
            done,
            read_to_the_end,
            warning.is_some(),
            entries(),
        ));
    }
    if read_to_the_end {
        for key in &session.asset_keys {
            session.write(&measured_materialization(key, entries(), measured));
        }
    }
    session.close();
}

/// Writes the acceptance gates' passes a run held for its outcome ([`gate_verdict`]), for a run that
/// ends on an error and so reports no outcome; nothing without a session.
pub fn report_gate_passes() {
    if let Some(session) = session() {
        session.write_gate_passes();
    }
}

/// The command asked nothing because `what` is not there yet.
///
/// The host's line, and under a session the failed readiness check (`waits for`). The command then
/// reports its outcome (`waiting`), which closes the session, and exits 0.
pub fn not_ready(what: &str) {
    println!("foundation-job-not-ready {what}");
    let Some(session) = session() else {
        return;
    };
    if let (Some(asset), Some(ready)) = (
        session.extra("check_asset_key"),
        session.extra("ready_check"),
    ) {
        session.write(&asset_check(
            asset,
            ready,
            false,
            Severity::Error,
            [("waits for".to_owned(), json!(what))],
        ));
    }
    session.mark_not_ready();
}

#[cfg(test)]
mod tests;
