//! The Dagster Pipes messages the publisher writes: one module, so every command reports in the
//! protocol's one shape.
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
//!   two plain lines below from stdout (`systemd_pipes.py`, `job_specs.py`).
//!
//! A command's outcome and its not-ready go through [`outcome`] and [`not_ready`] only (the semgrep
//! rule `job-outcome-goes-through-pipes` refuses another printer). They print the host's line
//! (`foundation-job-outcome <word>`, `foundation-job-not-ready <what>`, read until the host retires)
//! and, under a session, report the lane's checks (the extras `ready_check` and `done_check` on
//! `check_asset_key`) and, for a run that read to the end, a materialization of each of the run's
//! assets with the run's summary as metadata. Every such run materializes (Dagster Pipes wants every
//! output of the step); the step gives each its data version, which changes only when the run wrote.
//! What a run measured of one table on the way (the shared commit's `current_records`) joins that
//! table's materialization ([`record`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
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
/// (`lineage_stewardship_lane`). What a child judges of an acceptance gate and measures of a table
/// goes to the run by [`GATE_RELAY_ENV`] instead ([`child_of_the_run`]).
pub const BOOTSTRAP_ENV: [&str; 2] = [MESSAGES_ENV, CONTEXT_ENV];
/// The variable naming the file a run's child appends its acceptance gates' verdicts and what it
/// measured of its tables ([`record`]) to, one JSON line each, for the run to report
/// ([`GateRelay`]): a child has no session (`BOOTSTRAP_ENV`).
pub const GATE_RELAY_ENV: &str = "FOUNDATION_PIPES_GATE_RELAY";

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

/// The check message of an acceptance gate's verdict on `table` (addendum 2026-12-09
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

/// Records an acceptance gate's verdict on `table` ([`gate_check`]) where the gate is judged,
/// passed or refused: under a session the code location shows it as the table's check, and a
/// refusal fails that check. A run that judges the gate on the table more than once (a 시도 at a
/// time, a file at a time) reports one result of them all ([`gate_result`]), with its outcome
/// ([`outcome`]) or, for a run that ends on an error, from `main` ([`report_gates`]). A run's child
/// ([`child_of_the_run`]) hands the verdict to the run ([`GATE_RELAY_ENV`]). Without either (the
/// host) nothing is written, and a refusal's error names the gate.
///
/// # Errors
/// As [`gate_check`].
pub fn gate_verdict(
    gate: &str,
    table: &str,
    passed: bool,
    entries: impl IntoIterator<Item = (String, Value)>,
) -> anyhow::Result<()> {
    let entries: Map<String, Value> = entries.into_iter().collect();
    gate_check(gate, table, passed, entries.clone())?;
    let judged = Judgment { passed, entries };
    if let Some(session) = session() {
        session.gate((gate.to_owned(), table.to_owned()), judged);
    } else {
        relay(&relayed(gate, table, &judged));
    }
    Ok(())
}

/// Drops the refusals of `gate` on `table` the run recorded ([`gate_verdict`]): what they refused has given way to
/// a later file the gate passed, so the run ends on that one's verdict.
pub fn drop_refusals(gate: &str, table: &str) {
    if let Some(session) = session() {
        let mut verdicts = session.gates.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(judged) = verdicts
            .judged
            .get_mut(&(gate.to_owned(), table.to_owned()))
        {
            judged.retain(|verdict| verdict.passed);
        }
    }
}

/// Hands `line` to the run this process is a child of ([`GATE_RELAY_ENV`]); nothing without one. As
/// a session's write, a failed write is not the command's failure: the code location then says the
/// check was not judged.
fn relay(line: &Value) {
    let Some(path) = settings::one(GATE_RELAY_ENV).ok().flatten() else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

/// One verdict of a gate on a table ([`gate_verdict`]).
#[derive(Debug, Clone, PartialEq)]
struct Judgment {
    passed: bool,
    entries: Map<String, Value>,
}

/// The relay line of what a run's child measured of `table` ([`record`]).
fn relayed_record(table: &str, entries: &Map<String, Value>) -> Value {
    json!({"table": table, "recorded": entries})
}

/// The relay line of a verdict a run's child gave ([`GATE_RELAY_ENV`]).
fn relayed(gate: &str, table: &str, judged: &Judgment) -> Value {
    json!({"gate": gate, "table": table, "passed": judged.passed, "entries": judged.entries})
}

/// The one result of every verdict a run gave a gate on `table`: passed only when every verdict
/// passed. Its metadata is the deciding verdict's (the first refusal, else the last pass); a gate
/// judged more than once adds how many times (`judgments`) and every refusal's own metadata
/// (`refusals`: the 시도 a refusal held, say, each with its numbers). None for a gate the list does
/// not name for the table, which [`gate_verdict`] refused already.
fn gate_result(gate: &str, table: &str, judgments: &[Judgment]) -> Option<Value> {
    let refusals: Vec<&Map<String, Value>> = judgments
        .iter()
        .filter(|judged| !judged.passed)
        .map(|judged| &judged.entries)
        .collect();
    let deciding = judgments
        .iter()
        .find(|judged| !judged.passed)
        .or_else(|| judgments.last())?;
    let mut entries = deciding.entries.clone();
    if judgments.len() > 1 {
        entries.insert("judgments".to_owned(), json!(judgments.len()));
        entries.insert("refusals".to_owned(), json!(refusals));
    }
    gate_check(gate, table, refusals.is_empty(), entries).ok()
}

/// Readies `command`, a child of this run, to run without the run's session ([`BOOTSTRAP_ENV`])
/// and to hand the acceptance gates it judges and what it measures of its tables to the run
/// ([`GATE_RELAY_ENV`]): once the child has ended, passed or failed, [`GateRelay::take`] records
/// them as this run's own.
#[must_use]
pub fn child_of_the_run(command: &mut Command) -> GateRelay {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for name in BOOTSTRAP_ENV {
        command.env_remove(name);
    }
    let path = std::env::temp_dir().join(format!(
        "foundation-pipes-gates-{}-{}.jsonl",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    command.env(GATE_RELAY_ENV, &path);
    GateRelay { path }
}

/// The file a child of the run hands what it judged and measured to ([`child_of_the_run`]).
#[derive(Debug)]
pub struct GateRelay {
    path: PathBuf,
}

impl GateRelay {
    /// The file's path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Records what the child judged as this run's verdicts ([`gate_verdict`]) and what it measured
    /// of a table as this run's ([`record`]), in the child's order; nothing for a child that did
    /// neither.
    ///
    /// # Errors
    /// The file is unreadable or holds a line that is neither, or a verdict names a gate the list
    /// does not name for its table.
    pub fn take(self) -> anyhow::Result<()> {
        for line in self.lines()? {
            let table = line["table"].as_str();
            if let (Some(table), Some(entries)) = (table, line["recorded"].as_object()) {
                record(table, entries.clone());
            } else if let (Some(gate), Some(table), Some(passed), Some(entries)) = (
                line["gate"].as_str(),
                table,
                line["passed"].as_bool(),
                line["entries"].as_object(),
            ) {
                gate_verdict(gate, table, passed, entries.clone())?;
            } else {
                anyhow::bail!(
                    "{} holds a line that is no gate verdict and no table's record: {line}",
                    self.path.display()
                );
            }
        }
        Ok(())
    }

    /// The lines the child handed over, in its order.
    fn lines(&self) -> anyhow::Result<Vec<Value>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        Ok(text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?)
    }
}

impl Drop for GateRelay {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the run measured of each table, by asset key, for its materialization ([`record`]).
static RECORDED: Mutex<BTreeMap<String, Map<String, Value>>> = Mutex::new(BTreeMap::new());

/// Records `entries` of the Iceberg table `table` (`silver.x`) for its materialization: the run's
/// outcome reports them on that table's asset, a later entry of a name replacing an earlier one,
/// so a run that commits a table twice reports its last commit. Nothing is written here: a run
/// without a session, or one that does not materialize the table, reports none of it. A run's child
/// ([`child_of_the_run`]) hands it to the run too: the step reads there which tables the run changed
/// (their contract checks and data versions). The shared data commit records each table's
/// `current_records` (`lakehouse_data_commit`, W121g).
pub fn record(table: &str, entries: impl IntoIterator<Item = (String, Value)>) {
    let entries: Map<String, Value> = entries.into_iter().collect();
    if session().is_none() {
        relay(&relayed_record(table, &entries));
    }
    RECORDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(asset_key(table))
        .or_default()
        .extend(entries);
}

/// What [`record`] holds of `asset_key`.
fn recorded(asset_key: &str) -> Vec<(String, Value)> {
    RECORDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(asset_key)
        .map(|entries| entries.clone().into_iter().collect())
        .unwrap_or_default()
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
/// once (a 시도 at a time, a file at a time): every verdict is kept, and the check's one result
/// ([`gate_result`]) is written with the run's outcome, or for a run that ends on an error, by
/// `main` ([`report_gates`]).
#[derive(Debug, Default)]
struct GateVerdicts {
    /// The (gate, table) checks written.
    written: BTreeSet<(String, String)>,
    /// The verdicts not yet written, by (gate, table), in the order they were given.
    judged: BTreeMap<(String, String), Vec<Judgment>>,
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

    /// Keeps a verdict of a (gate, table) whose result is not written yet.
    fn gate(&self, key: (String, String), judged: Judgment) {
        let mut verdicts = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        if !verdicts.written.contains(&key) {
            verdicts.judged.entry(key).or_default().push(judged);
        }
    }

    /// Writes each kept check's one result ([`gate_result`]).
    fn write_gates(&self) {
        let judged = {
            let mut verdicts = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
            let judged = std::mem::take(&mut verdicts.judged);
            verdicts.written.extend(judged.keys().cloned());
            judged
        };
        for ((gate, table), judgments) in judged {
            if let Some(message) = gate_result(&gate, &table, &judgments) {
                self.write(&message);
            }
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

/// What a serving run (a by-PNU bake) read and served (coordinator 2026-12-10, W134): the Gold snapshot it read as its
/// table's head against the snapshot the served packs reflect at its end. A command puts it in its outcome's summary as
/// `findings`; the `served_current` check every lane carries judges it (`orchestration/foundation_dagster/findings.py`), so a
/// service left behind its Gold is the lane's incident and not only a line on stdout.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct Findings {
    /// The Gold snapshot a serving run read as its table's head; none for a run that serves nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gold_snapshot: Option<String>,
    /// The Gold snapshot the served packs reflect at the run's end; none while the lane's store serves none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_snapshot: Option<String>,
    /// The served units whose heads the live hostname read right after the run's publish (2026-12-15
    /// addendum); 0 from a bake that published nothing, none from a command that bakes none. The `heads_warm` check
    /// judges it with [`Self::heads_unwarmed`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heads_warmed: Option<u64>,
    /// The served units whose warming read failed: their first visitor reads the heads from R2.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heads_unwarmed: Option<u64>,
    /// What a takeover baked of the one 시도 it bakes alone first; none from every other run. The blocking
    /// `first_sido_held` check judges it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_sido: Option<FirstSido>,
    /// The parcel edition collector's: the served edition against the newest one it knows. The
    /// `served_edition_current` check judges it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition_lag: Option<EditionLag>,
    /// What a run that names a 시도 to verify found when it held a sample of that 시도's Gold rows to what is
    /// served; none from every other run. The `served_matches_gold` check judges it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_vs_gold: Option<ServedVsGold>,
}

/// A sample of one 시도's current Gold rows, at the snapshot the served packs reflect, rendered as the bake renders
/// them and held to the document the lane's packs serve and to the live hostname's answer
/// (`verify-<lane>-served-against-gold`).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ServedVsGold {
    /// The PNU prefix the sample was drawn from.
    pub prefix: String,
    /// The Gold snapshot the rows were read at.
    pub gold_snapshot: String,
    /// Rendered documents held to the served packs, and how many of them the packs serve with the same content.
    pub compared: u64,
    pub equal: u64,
    /// Keys the live hostname was asked for, how many answered, and the keys whose answer differs from the packs.
    pub live_asked: u64,
    pub live_answered: u64,
    pub live_drifted: u64,
    /// Requests that failed (a 5xx, a timeout, a 404 for a served document).
    pub live_failed: u64,
    /// The first keys that differ, of either comparison.
    pub differing: Vec<String>,
    /// Whether every sampled document is served as Gold renders it, live included.
    pub held: bool,
}

/// The served parcel edition against the newest edition the contract and its accepted objects hold: how long the
/// newest has waited unserved, and how long it may (the source contract's `readiness.max_served_lag_days`).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct EditionLag {
    /// The edition the contract serves (`served_edition`).
    pub served: String,
    /// The newest edition the contract and its accepted objects hold.
    pub newest: String,
    /// Days since the provider finished extracting the newest edition, while another is served; 0 when it is served.
    pub unserved_days: i64,
    /// How many days it may wait (`readiness.max_served_lag_days`).
    pub max_unserved_days: i64,
}

/// A takeover's first 시도, baked alone by the lane itself (owner 2026-12-16): the run bakes the rest and publishes
/// only when it held.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct FirstSido {
    /// The PNU prefixes it baked.
    pub prefixes: Vec<String>,
    /// The shards it baked.
    pub shards: u64,
    /// The documents they hold.
    pub documents: u64,
    /// The documents that answer only that they are withheld.
    pub withheld: u64,
    /// Whether it held: documents baked and none withheld.
    pub held: bool,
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
/// was unreachable for the run, say. The word stands; under a
/// session the done check fails with severity WARN and names `warning` ([`done_check`]), which
/// Dagster shows and alerts on as any warning. Without a session the warning is only in `summary`.
pub fn outcome_warned(word: &str, summary: Option<&Value>, warning: Option<&str>) {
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
    session.write_gates();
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
            session.write(&materialization(key, entries().chain(recorded(key))));
        }
    }
    session.close();
}

/// Writes the acceptance gates' results a run held for its outcome ([`gate_verdict`]), for a run
/// that ends on an error and so reports no outcome; nothing without a session.
pub fn report_gates() {
    if let Some(session) = session() {
        session.write_gates();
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
