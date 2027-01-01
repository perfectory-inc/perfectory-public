//! The 법정동 pairing rules (SSOT 25).
//!
//! The lineage stewardship lane's pairing judges, plans and hands on with these alone
//! (`legal_dong_pairing_load`).
//!
//! They were moved from `legal_dong_code_change_pairs.py` and `code_go_kr_legal_dong.py` one rule
//! at a time; each still replays the answers those gave on their own synthetic tests (`golden/`),
//! and a one-시도 shadow run of both matched pair for pair before the Python left.
//! One answer is not theirs any more: they left a 면 made a 읍 to the official record, which goes back a few years only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::legal_dong_code_change_stage::PairInForce;

/// The version of what these rules pair: raise it in the change that pairs a code otherwise. A lane's code version
/// counts it, and not the rules' own files.
pub const CODE_VERSION: &str = "1";

mod evidence;
mod inputs;
mod pair_changes;
mod plan;
mod steward;
mod validate;
pub use evidence::{edition_evidence, evidence_codes, land_sets, Parcel};
pub use inputs::{
    db_decisions, official_links, pairing_run_id, snapshot_rows, DECISION_EXPORT_SCHEMA,
};
pub use pair_changes::{
    code_level, pair_changes, Against, Contradicted, DecidedPair, Evidence, JibunEvidence, Land,
    OffWindowMove, OfficialLink, Pair, PairingInputs, PairingResult, ReviewItem,
    StewardContradiction, TableRow,
};
pub use plan::{
    crosswalk_of_changes, plan_derivation, Plan, PlanCounts, PlanInputs, PlanReview, SupersededPair,
};
pub use steward::{
    fold_steward_decisions, projection_document, review_handoff, steward_rows, ProjectionDocument,
    StewardDecision,
};
pub use validate::{judge_run, judgement_summary, validate_summary, Judgement, ValidateInputs};

/// A merged 시도 the crosswalk carries back: every 시군구 under `new_code` maps onto `old_codes`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GovernedSido {
    /// The merged 시도 (2 digits).
    pub new_code: String,
    /// The 시도 it supersedes that the cadastral parcel set still carries.
    pub old_codes: Vec<String>,
    /// The earliest day a 시도 pair names, `""` when none does.
    pub effective_date: String,
}

/// One 시군구 of a governed 시도: the code the cadastral parcel set still carries, and the current one.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CrosswalkEntry {
    /// The 시군구 the cadastral parcel set carries (5 digits).
    pub old_code: String,
    /// The current 시군구 (5 digits).
    pub new_code: String,
    /// The chosen pair's day.
    pub effective_date: String,
    /// The chosen pair's evidence.
    pub source: String,
}

/// The 시군구 crosswalk the hub exports read.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Crosswalk {
    /// The governed 시도.
    pub sido: Vec<GovernedSido>,
    /// Their 시군구, one entry per current code.
    pub sigungu: Vec<CrosswalkEntry>,
}

/// A current 시군구 that is not one crosswalk entry: carried from two old codes, or split into two.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CrosswalkReview {
    /// Always `crosswalk`.
    pub kind: String,
    /// The current 시군구.
    pub new_code: String,
    /// Always `not_one_to_one`.
    pub reason: String,
    /// The old 시군구 carried onto it.
    pub old_codes: Vec<String>,
    /// The current codes its one old code splits into; empty when it has several.
    pub split_into: Vec<String>,
}

/// The first `digits` digits of a code (all of it when shorter).
fn head(code: &str, digits: usize) -> &str {
    code.get(..digits).unwrap_or(code)
}

/// The 시군구 crosswalk and the merged 시도 it governs, from the pairs in force, old → new like them
/// (`code_go_kr_legal_dong.sigungu_crosswalk`).
///
/// A 시도 is governed when a 시도-level pair moves a 시도 the cadastral parcel set still carries onto
/// one it does not: the map keeps the old codes, so every hub code under the new 시도 is carried
/// back. Only 시군구 pairs from a governed 시도 onto one of the 시도 it supersedes enter. A current
/// code carried from two old codes, or an old code split into two current ones, goes to review.
#[must_use]
pub fn sigungu_crosswalk(
    pairs: &[PairInForce],
    cadastral_sido: &BTreeSet<&str>,
) -> (Crosswalk, Vec<CrosswalkReview>) {
    let mut supersedes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut effective: BTreeMap<&str, &str> = BTreeMap::new();
    for pair in pairs.iter().filter(|pair| pair.level == "sido") {
        let (old, new) = (head(&pair.old_code, 2), head(&pair.new_code, 2));
        if cadastral_sido.contains(old) && !cadastral_sido.contains(new) {
            supersedes.entry(new).or_default().insert(old);
            let earliest = effective.entry(new).or_insert("");
            let day = pair.effective_date.as_str();
            if !day.is_empty() && (earliest.is_empty() || day < *earliest) {
                *earliest = day;
            }
        }
    }
    let mut by_current: BTreeMap<&str, Vec<&PairInForce>> = BTreeMap::new();
    let mut by_old: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for pair in pairs.iter().filter(|pair| pair.level == "sigungu") {
        let (current, old) = (head(&pair.new_code, 5), head(&pair.old_code, 5));
        if supersedes
            .get(head(current, 2))
            .is_some_and(|olds| olds.contains(head(old, 2)))
        {
            by_current.entry(current).or_default().push(pair);
            by_old.entry(old).or_default().insert(current);
        }
    }
    let mut crosswalk = Crosswalk::default();
    let mut review = Vec::new();
    for (current, found) in &by_current {
        let olds: BTreeSet<&str> = found.iter().map(|pair| head(&pair.old_code, 5)).collect();
        let only = if olds.len() == 1 {
            olds.first().copied()
        } else {
            None
        };
        let split = only.map(|old| &by_old[old]);
        // An official pair before an inferred one; among equals, the first by source.
        let chosen = found
            .iter()
            .min_by_key(|pair| (!pair.source.starts_with("official"), pair.source.as_str()));
        match (only, split, chosen) {
            (Some(old), Some(currents), Some(chosen)) if currents.len() == 1 => {
                crosswalk.sigungu.push(CrosswalkEntry {
                    old_code: old.to_owned(),
                    new_code: (*current).to_owned(),
                    effective_date: chosen.effective_date.clone(),
                    source: chosen.source.clone(),
                });
            }
            _ => review.push(CrosswalkReview {
                kind: "crosswalk".to_owned(),
                new_code: (*current).to_owned(),
                reason: "not_one_to_one".to_owned(),
                old_codes: olds.iter().map(|code| (*code).to_owned()).collect(),
                split_into: split
                    .map(|currents| currents.iter().map(|code| (*code).to_owned()).collect())
                    .unwrap_or_default(),
            }),
        }
    }
    crosswalk.sido = supersedes
        .into_iter()
        .map(|(sido, olds)| GovernedSido {
            new_code: sido.to_owned(),
            old_codes: olds.into_iter().map(str::to_owned).collect(),
            effective_date: effective.get(sido).copied().unwrap_or_default().to_owned(),
        })
        .collect();
    (crosswalk, review)
}

#[cfg(test)]
mod tests;
