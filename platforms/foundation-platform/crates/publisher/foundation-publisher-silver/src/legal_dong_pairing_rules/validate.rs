//! A pairing judged and not written: what `legal_dong_code_change_pairs.py --validate-only
//! --inputs` reports, from the same work folder, for the shadow run that compares the two (SSOT 25).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::{
    fold_steward_decisions, offered_now, pairing_run_id, plan_derivation, Evidence, OfficialLink,
    Plan, PlanInputs, StewardDecision, TableRow,
};
use crate::{legal_dong_code_change_stage::ChangeRow, vworld_parcel_editions::cadastral_sido};
use foundation_publisher_core::legal_dong_table::CONTRACT_JSON;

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

/// What a run decides: its run id, the plan, the steward rows not recorded yet and each steward
/// decision's verdict.
#[derive(Clone, Debug)]
pub struct Judgement {
    /// The run's `derivation_run_id`.
    pub run_id: String,
    /// The plan, with the steward rows folded in.
    pub plan: Plan,
    /// The steward rows to append, each decision its own load unit.
    pub steward: Vec<ChangeRow>,
    /// {decision: `recorded` or `rejected: <why>`}.
    pub verdicts: BTreeMap<String, String>,
}

/// The pairing over `inputs`.
///
/// The steward decisions are judged against the list as it stands before them; those not recorded
/// yet make the pairing run again, so the plan already carries them.
///
/// # Errors
/// A contract cannot be read, or the plan fails.
pub fn judge_run(
    connection: &duckdb::Connection,
    inputs: &ValidateInputs<'_>,
    jibun: &Evidence,
) -> anyhow::Result<Judgement> {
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
    let offered = offered_now(&plan.review, inputs.rows)?;
    let (steward, verdicts) =
        fold_steward_decisions(inputs.decisions, &plan.review, &codes, &offered, inputs.now);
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
    Ok(Judgement {
        run_id,
        plan,
        steward,
        verdicts,
    })
}

/// The summary every run gives: the plan's counts, its run id and the steward decisions' verdicts.
///
/// # Errors
/// The counts do not serialize.
pub fn judgement_summary(judgement: &Judgement) -> anyhow::Result<Map<String, Value>> {
    let mut summary = match serde_json::to_value(&judgement.plan.counts)? {
        Value::Object(counts) => counts,
        _ => Map::new(),
    };
    summary.insert("run_id".into(), judgement.run_id.clone().into());
    summary.insert(
        "steward_decisions".into(),
        serde_json::to_value(&judgement.verdicts)?,
    );
    Ok(summary)
}

/// The summary of a run that judges and writes nothing: [`judgement_summary`] and the rows it
/// would append (`old_code`, `new_code`, `level`, `source`, `detail`).
///
/// # Errors
/// As [`judgement_summary`].
pub fn validate_summary(judgement: &Judgement) -> anyhow::Result<Value> {
    let mut summary = judgement_summary(judgement)?;
    summary.insert(
        "would_append".into(),
        judgement
            .plan
            .fresh_changes
            .iter()
            .map(|row| {
                json!({"old_code": row.old_code, "new_code": row.new_code, "level": row.level,
                       "source": row.source, "detail": row.detail})
            })
            .collect(),
    );
    Ok(Value::Object(summary))
}
