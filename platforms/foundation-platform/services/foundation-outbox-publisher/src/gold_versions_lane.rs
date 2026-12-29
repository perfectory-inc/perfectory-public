//! `run-gold-versions`: a Gold of appended row versions as one AWS lane command (B5 of the
//! Basin move).
//!
//! The host ran each as `gold-versions-build.sh <lane>`: the lane's `build-*-versions` command
//! with its summary file, then the outcome line from that summary. Here the lane's contract names
//! the command (`BUILD` in its environment), which runs as a child of this one with this run's
//! environment (its catalog client, its tables) and a summary in the run's output folder; only
//! this command reports to Dagster: the outcome from that summary, and each acceptance gate the
//! build judged as the build hands it over (`pipes::child_of_the_run`), one result a gate a table.
//! The host's takeover verdict does not move: every lane that moves serves its versions table
//! already.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use foundation_publisher_core::{code_change, pipes};
use serde_json::Value;

use crate::{
    kind_versions_build::SUMMARY_ENV,
    lineage_stewardship_lane::{publisher, read_json},
};
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS";

/// One run of the lane's build.
///
/// # Errors
/// The contract names no build command, the build fails, or its summary names no outcome.
pub(crate) fn run_lane() -> anyhow::Result<()> {
    let build = settings::required(&format!("{PREFIX}_BUILD"))?;
    ensure!(
        is_versions_build(&build),
        "{PREFIX}_BUILD is {build:?}: not a build-*-versions command"
    );
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    built(&build, &work, &[])?.map_or(Ok(()), |summary| report(&build, with_findings(summary)))
}

/// Runs `build` in `work`, `env` over this run's environment: its summary, or `None` once it is
/// reported as waiting for an input that is not loaded yet.
///
/// # Errors
/// The build fails, or its summary cannot be read.
pub(crate) fn built(
    build: &str,
    work: &Path,
    env: &[(&str, OsString)],
) -> anyhow::Result<Option<Value>> {
    let summary_path = work.join("summary.json");
    let mut env = env.to_vec();
    env.push((SUMMARY_ENV, summary_path.clone().into()));
    publisher(build, &env)?;
    let summary = read_json(&summary_path)?;
    if summary["outcome"] == "waiting" {
        // An input is not loaded yet: not ready, as a Silver load whose input has not loaded.
        let input = summary["waiting_for"].as_str().unwrap_or("an input");
        println!("gold-versions-lane {build} waiting for {input}");
        pipes::not_ready(&format!(
            "{input} {}",
            crate::gold_versions_commit::NOT_LOADED
        ));
        pipes::outcome("waiting", Some(&summary));
        return Ok(None);
    }
    Ok(Some(summary))
}

/// Reports what `build` came to by its `summary`.
///
/// # Errors
/// The summary names no outcome.
pub(crate) fn report(build: &str, summary: Value) -> anyhow::Result<()> {
    let word = outcome_word(&summary)?;
    println!("gold-versions-lane {build} {}", summary_line(&summary));
    // `unchanged`: what the build would make is at the run's code version already. A rehearsal left the table as it was.
    let rebuilt = code_change::rebuild()?.filter(|_| summary["outcome"] == "unchanged");
    pipes::outcome(
        word,
        Some(&code_change::settled(summary, rebuilt.as_deref())),
    );
    Ok(())
}

/// The summary with the lane's `findings` (orchestration/foundation_dagster/findings.py): the base pins
/// its inputs no longer held (`lost_base_pins`), none from a
/// build that reads no base side. The shared check `base_pins_held` judges them, so a lost pin is
/// the lane's incident and not only a line of its summary.
fn with_findings(mut summary: Value) -> Value {
    let lost = match summary.get("lost_base_pins") {
        Some(Value::Object(lost)) => Value::Object(lost.clone()),
        _ => Value::Object(serde_json::Map::new()),
    };
    if let Value::Object(fields) = &mut summary {
        fields.insert(
            "findings".to_owned(),
            serde_json::json!({ "lost_base_pins": lost }),
        );
    }
    summary
}

fn is_versions_build(command: &str) -> bool {
    command
        .strip_prefix("build-")
        .and_then(|rest| rest.strip_suffix("-versions"))
        .is_some_and(|kind| !kind.is_empty())
}

/// The job's word for the build's summary, as the host script read it: `committed` changed the
/// table; `unchanged` and `rehearsed` did not.
fn outcome_word(summary: &Value) -> anyhow::Result<&'static str> {
    match summary["outcome"]
        .as_str()
        .context("the build's summary names no outcome")?
    {
        "committed" => Ok("changed"),
        // A rehearsal built and compared, and left the table as it was.
        "unchanged" | "rehearsed" => Ok("unchanged"),
        // An input's current table is not built yet: Dagster shows it as a hold.
        "held" => Ok("held"),
        other => {
            anyhow::bail!(
                "the build's summary says {other:?}: neither committed, unchanged, rehearsed nor held"
            )
        }
    }
}

/// The host script's journal fields: the outcome, the version committed and the keys it changed,
/// and the 시도 a refusal held (`kind_versions_build::hold`), when any.
fn summary_line(summary: &Value) -> String {
    let changed: u64 = ["added", "changed", "removed"]
        .iter()
        .filter_map(|key| summary["diff"][key].as_u64())
        .sum();
    let held = summary["held"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|held| held["sido"].as_str())
        .collect::<Vec<_>>();
    format!(
        "outcome={} version_seq={} keys_changed={changed}{}",
        summary["outcome"].as_str().unwrap_or("-"),
        summary["version_seq"]
            .as_i64()
            .map_or_else(|| "-".to_owned(), |sequence| sequence.to_string()),
        if held.is_empty() {
            String::new()
        } else {
            format!(" held={}", held.join(","))
        },
    )
}

#[cfg(test)]
mod tests;
