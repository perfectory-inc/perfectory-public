//! A pairing judged and not written: what `legal_dong_code_change_pairs.py --validate-only
//! --inputs` reports, from the same work folder, for the shadow run that compares the two (SSOT 25).

use std::collections::BTreeSet;

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::{
    fold_steward_decisions, pairing_run_id, plan_derivation, Evidence, OfficialLink, PlanInputs,
    StewardDecision, TableRow,
};
use crate::{
    code_go_kr_legal_dong_contract::CONTRACT_JSON, legal_dong_code_change_stage::ChangeRow,
    vworld_parcel_editions::cadastral_sido,
};

/// What a validating run reads.
#[derive(Clone, Copy, Debug)]
pub struct ValidateInputs<'a> {
    /// The full table's rows of the snapshot paired.
    pub rows: &'a [TableRow],
    /// The change table as recorded.
    pub recorded: &'a [ChangeRow],
    /// The parcel source contract (its served edition names the cadastral 시도).
    pub parcel_source: &'a Value,
    /// The steward decisions to fold in.
    pub decisions: &'a [(String, StewardDecision)],
    /// The official parcel-number links; `None` leaves that step off.
    pub official_links: Option<&'a [OfficialLink]>,
    /// The Bronze key of the full table paired.
    pub table_source_record_id: &'a str,
    /// The run's time.
    pub now: DateTime<Utc>,
}

/// The summary of a run that judges and writes nothing.
///
/// Its run id, the steward decisions' verdicts, the plan's counts and the rows it would append
/// (`old_code`, `new_code`, `level`, `source`, `detail`): the keys the Python rules'
/// `--validate-only` summary gives them.
///
/// The steward decisions are judged against the list as it stands before them; those not recorded
/// yet make the pairing run again, as a writing run does.
///
/// # Errors
/// A contract cannot be read, or the plan fails.
pub fn validate_run(
    connection: &duckdb::Connection,
    inputs: &ValidateInputs<'_>,
    jibun: &Evidence,
) -> anyhow::Result<Value> {
    let pairing = serde_json::from_str::<Value>(CONTRACT_JSON)?["pairing"].clone();
    let number = |value: &Value, name: &str| {
        value
            .as_f64()
            .with_context(|| format!("the source contract's pairing names no {name}"))
    };
    let cadastral = cadastral_sido(inputs.parcel_source)?;
    let cadastral: BTreeSet<&str> = cadastral.iter().map(String::as_str).collect();
    let run_id = pairing_run_id(inputs.table_source_record_id, inputs.now);
    let plan_of = |recorded: &[ChangeRow]| -> anyhow::Result<_> {
        plan_derivation(
            connection,
            &PlanInputs {
                rows: inputs.rows,
                recorded,
                min_share: number(&pairing["jibun_overlap_min_share"], "min_share")?,
                land_tolerance: (
                    number(
                        &pairing["land_match"]["area_relative_tolerance"],
                        "tolerance",
                    )?,
                    number(
                        &pairing["land_match"]["area_absolute_tolerance_m2"],
                        "tolerance",
                    )?,
                ),
                cadastral: &cadastral,
                derivation_run_id: &run_id,
                now: inputs.now,
                jibun,
                official_links: inputs.official_links,
            },
        )
    };
    let mut plan = plan_of(inputs.recorded)?;
    let codes = inputs
        .rows
        .iter()
        .map(|row| row.region_cd.clone())
        .collect();
    let (steward, verdicts) =
        fold_steward_decisions(inputs.decisions, &plan.review, &codes, inputs.now);
    let known: BTreeSet<&str> = inputs
        .recorded
        .iter()
        .map(|row| row.change_key.as_str())
        .collect();
    let steward: Vec<ChangeRow> = steward
        .into_iter()
        .filter(|row| !known.contains(row.change_key.as_str()))
        .collect();
    if !steward.is_empty() {
        plan = plan_of(&[inputs.recorded, &steward].concat())?;
    }
    let mut summary = match serde_json::to_value(&plan.counts)? {
        Value::Object(counts) => counts,
        _ => Map::new(),
    };
    summary.insert("run_id".into(), run_id.into());
    summary.insert("steward_decisions".into(), serde_json::to_value(verdicts)?);
    summary.insert(
        "would_append".into(),
        plan.fresh_changes
            .iter()
            .map(|row| {
                json!({"old_code": row.old_code, "new_code": row.new_code, "level": row.level,
                       "source": row.source, "detail": row.detail})
            })
            .collect(),
    );
    Ok(Value::Object(summary))
}

/// The summary keys only one engine writes, or that differ by the run (its id, the time).
const UNCOMPARED: [&str; 5] = ["job", "status", "reads", "run_id", "rules_version"];

/// Where two validating runs' summaries differ: one line per key. Empty when they agree.
///
/// `would_append` is compared as a set of rows (each engine orders its own), and its line names
/// only the rows one engine alone would append.
#[must_use]
pub fn summary_differences(python: &Value, rust: &Value) -> Vec<String> {
    let rows = |summary: &Value| -> BTreeSet<String> {
        summary["would_append"]
            .as_array()
            .map(|rows| rows.iter().map(Value::to_string).collect())
            .unwrap_or_default()
    };
    let keys: BTreeSet<&String> = [python, rust]
        .iter()
        .filter_map(|summary| summary.as_object())
        .flat_map(Map::keys)
        .filter(|key| !UNCOMPARED.contains(&key.as_str()))
        .collect();
    keys.into_iter()
        .filter_map(|key| {
            if key == "would_append" {
                let (left, right) = (rows(python), rows(rust));
                let only = |one: &BTreeSet<String>, other: &BTreeSet<String>| {
                    one.difference(other)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                return (left != right).then(|| {
                    format!(
                        "{key}: python only [{}] rust only [{}]",
                        only(&left, &right),
                        only(&right, &left)
                    )
                });
            }
            let (left, right) = (&python[key], &rust[key]);
            (left != right).then(|| format!("{key}: python {left} rust {right}"))
        })
        .collect()
}
