//! What a run hands to people and to the hub exports: the steward decisions it folds in, the
//! steward list the steward database loads, and the crosswalk projection
//! (`legal_dong_code_change_pairs.fold_steward_decisions`, `review_handoff`,
//! `projection_document`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use stewardship_domain::{
    evidence_etag,
    handoff::{HandoffItem, ReviewHandoff, HANDOFF_SCHEMA_VERSION},
    LegalDongCandidate, LegalDongEvidence, ReviewStatus,
};

use super::plan::{change_row, python_json, RowFields};
use super::{
    code_level, Crosswalk, CrosswalkEntry, GovernedSido, PlanReview, ReviewItem, TableRow,
};
use crate::legal_dong_code_change_stage::{ChangeRow, PAIR, STEWARD_SOURCE};
use crate::lineage_review_queue_stage::item_id;

/// The steward list's unit.
const REVIEW_UNIT: &str = "legal_dong";
/// The projection's schema.
const PROJECTION_SCHEMA: &str = "foundation-platform.sigungu_crosswalk_projection.v2";
/// The table the projection is a view of.
const CHANGE_CONTRACT: &str = "silver.legal_dong_code_change";

/// One staged steward decision: who, why, and the `OLD=NEW` pairs approved.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct StewardDecision {
    /// The steward's plain id.
    pub steward: String,
    /// Why, optional.
    pub reason: String,
    /// `OLD=NEW`.
    pub approve: Vec<String>,
    /// What the item offered when it was decided, by its fingerprint; the database's decisions name it.
    pub evidence_etag: Option<String>,
}

/// A string as Python's `repr` writes it: single quotes unless it holds one and no double quote.
fn python_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if other == quote => {
                out.push('\\');
                out.push(other);
            }
            other => out.push(other),
        }
    }
    out.push(quote);
    out
}

fn is_code(text: &str) -> bool {
    text.len() == 10 && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_steward_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._@-".contains(&byte))
}

/// Steward rows for approvals of items on the current steward list; anything else is refused with
/// the reason a person reads.
///
/// # Errors
/// The refusal, worded as the Python wrote it.
pub fn steward_rows(
    review: &[PlanReview],
    decision: &StewardDecision,
    table_codes: Option<&BTreeSet<String>>,
    derivation_run_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<ChangeRow>, String> {
    if !is_steward_id(&decision.steward) {
        return Err(format!(
            "--steward must be a plain id: {}",
            python_repr(&decision.steward)
        ));
    }
    let open_pairs: BTreeMap<&str, &ReviewItem> = review
        .iter()
        .filter_map(|item| match item {
            PlanReview::Pairing(pair @ ReviewItem::Pair { old_code, .. }) => {
                Some((old_code.as_str(), pair))
            }
            _ => None,
        })
        .collect();
    let source = format!("{STEWARD_SOURCE}{}", decision.steward);
    let mut rows = Vec::new();
    for approval in &decision.approve {
        let (old, new) = match approval.split_once('=') {
            Some((old, new)) if is_code(old) && is_code(new) => (old, new),
            _ => {
                return Err(format!(
                    "--approve takes OLD=NEW with two 10-digit codes: {}",
                    python_repr(approval)
                ))
            }
        };
        let Some(ReviewItem::Pair {
            status,
            jibun,
            candidates,
            as_of,
            ..
        }) = open_pairs.get(old).copied()
        else {
            return Err(format!(
                "{old} is not on the steward list; only listed changes can be approved"
            ));
        };
        if status != "steward" {
            return Err(format!(
                "{old} is {status} ({jibun}); the data decides it, not a steward"
            ));
        }
        if table_codes.is_some_and(|codes| !codes.contains(new))
            || (!candidates.is_empty() && !candidates.iter().any(|candidate| candidate == new))
        {
            let listed = if candidates.is_empty() {
                "a code in the full table".to_owned()
            } else {
                format!(
                    "[{}]",
                    candidates
                        .iter()
                        .map(|code| python_repr(code))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return Err(format!("{new} is not a candidate for {old} ({listed})"));
        }
        // The pair takes effect when the code list says OLD was abolished, never on the day it
        // was decided or recorded: an undated pair is in no lineage window.
        if as_of.is_empty() {
            return Err(format!(
                "{old} has no abolished date in the code list; an undated pair cannot be placed in any window"
            ));
        }
        let fields = RowFields {
            level: Some(code_level(old).to_owned()),
            effective_date: as_of,
            rule_verdict: Some("steward".to_owned()),
            detail: decision.reason.trim(),
        };
        rows.push(change_row(
            PAIR,
            &source,
            old,
            new,
            derivation_run_id,
            now,
            fields,
        ));
    }
    if rows.is_empty() {
        return Err("a steward decision needs at least one --approve".to_owned());
    }
    Ok(rows)
}

/// An open pair's candidates as the steward list has them, with their names and creation dates from the table.
fn offered(by_code: &BTreeMap<&str, &TableRow>, candidates: &[String]) -> anyhow::Result<String> {
    let listed: Vec<LegalDongCandidate> = candidates
        .iter()
        .map(|code| {
            let row = by_code.get(code.as_str());
            LegalDongCandidate {
                code: code.clone(),
                name: row.map(|row| row.full_name.clone()).unwrap_or_default(),
                created_date: row.map(|row| row.created_date.clone()).unwrap_or_default(),
            }
        })
        .collect();
    python_json(&listed)
}

fn by_code(rows: &[TableRow]) -> BTreeMap<&str, &TableRow> {
    rows.iter()
        .map(|row| (row.region_cd.as_str(), row))
        .collect()
}

fn review_status(status: &str) -> anyhow::Result<ReviewStatus> {
    Ok(serde_json::from_value(serde_json::Value::String(
        status.to_owned(),
    ))?)
}

/// {old code: the fingerprint of what its item offers now}, of every open pair.
///
/// # Errors
/// As [`review_handoff`].
pub fn offered_now(
    review: &[PlanReview],
    rows: &[TableRow],
) -> anyhow::Result<BTreeMap<String, String>> {
    let by_code = by_code(rows);
    review
        .iter()
        .filter_map(|item| match item {
            PlanReview::Pairing(ReviewItem::Pair {
                old_code,
                status,
                candidates,
                ..
            }) => Some((old_code, status, candidates)),
            _ => None,
        })
        .map(|(old_code, status, candidates)| {
            let etag = evidence_etag(review_status(status)?, &offered(&by_code, candidates)?);
            Ok((old_code.clone(), etag))
        })
        .collect()
}

/// The steward rows of every decision that still applies, and each decision's verdict: `recorded`,
/// or `rejected: <why>` so the operator sees what the list no longer supports.
#[must_use]
pub fn fold_steward_decisions(
    decisions: &[(String, StewardDecision)],
    review: &[PlanReview],
    table_codes: &BTreeSet<String>,
    offered_now: &BTreeMap<String, String>,
    now: DateTime<Utc>,
) -> (Vec<ChangeRow>, BTreeMap<String, String>) {
    let mut rows = Vec::new();
    let mut verdicts = BTreeMap::new();
    for (name, decision) in decisions {
        // The decision file's stem: `db:<id>`, or the staged file's name without its extension.
        let base = name.rsplit('/').next().unwrap_or(name);
        let stem = match base.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => base,
        };
        let run_id = format!("{STEWARD_SOURCE}{}:{stem}", decision.steward);
        let judged =
            steward_rows(review, decision, Some(table_codes), &run_id, now).and_then(|recorded| {
                match &decision.evidence_etag {
                    Some(made_on)
                        if recorded.iter().any(|row| {
                            row.old_code.as_ref().and_then(|old| offered_now.get(old))
                                != Some(made_on)
                        }) =>
                    {
                        Err("what it was decided on has changed since; decide it again".to_owned())
                    }
                    _ => Ok(recorded),
                }
            });
        match judged {
            Ok(recorded) => {
                rows.extend(recorded);
                verdicts.insert(name.clone(), "recorded".to_owned());
            }
            Err(why) => {
                verdicts.insert(name.clone(), format!("rejected: {why}"));
            }
        }
    }
    (rows, verdicts)
}

/// The steward list as the steward database loads it.
///
/// One item per open `pair`: its candidates with their names and creation dates from the table,
/// and what the run recorded about it. Other review kinds are a person's reading, never a pair to
/// approve.
///
/// # Errors
/// A status the steward database does not know, or JSON that does not serialize.
pub fn review_handoff(
    review: &[PlanReview],
    rows: &[TableRow],
    official_read: bool,
    official_partial_moves: &BTreeMap<String, usize>,
    now: DateTime<Utc>,
) -> anyhow::Result<ReviewHandoff> {
    let by_code = by_code(rows);
    let mut items = Vec::new();
    for item in review {
        let PlanReview::Pairing(ReviewItem::Pair {
            old_code,
            level,
            status,
            reason,
            candidates,
            jibun,
            split_into,
            waiting_for,
            as_of,
            name,
            ..
        }) = item
        else {
            continue;
        };
        let candidates_json = offered(&by_code, candidates)?;
        let evidence = LegalDongEvidence {
            name: name.clone(),
            level: level.clone(),
            abolished_date: as_of.clone(),
            rule: reason.clone(),
            jibun: jibun.clone(),
            split_into: split_into
                .iter()
                .map(|(code, count)| (code.clone(), *count as u64))
                .collect(),
            waiting_for: waiting_for.clone(),
            official_history: if official_read {
                "read"
            } else {
                "not_collected"
            }
            .to_owned(),
            official_partial_moves: official_partial_moves
                .get(old_code)
                .copied()
                .unwrap_or_default() as u64,
        };
        let status = review_status(status)?;
        items.push(HandoffItem {
            item_id: item_id(REVIEW_UNIT, old_code),
            subject_code: old_code.clone(),
            status,
            evidence_etag: evidence_etag(status, &candidates_json),
            candidates_json,
            from_snapshot_id: None,
            to_snapshot_id: None,
            evidence_json: Some(python_json(&evidence)?),
        });
    }
    Ok(ReviewHandoff {
        schema_version: HANDOFF_SCHEMA_VERSION.to_owned(),
        unit: REVIEW_UNIT.to_owned(),
        source: None,
        published_at_utc: now,
        item_count: items.len(),
        items,
    })
}

/// The file the hub exports read: the crosswalk view of the change table at `change_table_snapshot_id`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectionDocument {
    /// The projection's schema.
    pub schema_version: String,
    /// When the run built it.
    pub built_at_utc: DateTime<Utc>,
    /// The code table snapshot's day.
    pub legal_dong_snapshot_date: String,
    /// The code table snapshot's source record.
    pub legal_dong_snapshot_record: String,
    /// The change table it is a view of.
    pub change_table: String,
    /// The change table's snapshot.
    pub change_table_snapshot_id: String,
    /// The governed 시도.
    pub sido: Vec<GovernedSido>,
    /// Their 시군구.
    pub sigungu: Vec<CrosswalkEntry>,
}

/// The crosswalk as the projection file.
#[must_use]
pub fn projection_document(
    crosswalk: &Crosswalk,
    snapshot_date: &str,
    snapshot_record: &str,
    change_snapshot_id: &str,
    now: DateTime<Utc>,
) -> ProjectionDocument {
    ProjectionDocument {
        schema_version: PROJECTION_SCHEMA.to_owned(),
        built_at_utc: now,
        legal_dong_snapshot_date: snapshot_date.to_owned(),
        legal_dong_snapshot_record: snapshot_record.to_owned(),
        change_table: CHANGE_CONTRACT.to_owned(),
        change_table_snapshot_id: change_snapshot_id.to_owned(),
        sido: crosswalk.sido.clone(),
        sigungu: crosswalk.sigungu.clone(),
    }
}
