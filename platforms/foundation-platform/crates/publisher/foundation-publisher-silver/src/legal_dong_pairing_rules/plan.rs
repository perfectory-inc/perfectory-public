//! Everything one pairing run decides, without touching the lakehouse
//! (`legal_dong_code_change_pairs.plan_derivation`, root ADR-0143, ADR-0329).
//!
//! The change rows not yet recorded, the crosswalk the change table will hold once they are
//! appended, the steward list and the counts.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    code_level, pair_changes, sigungu_crosswalk, Against, Contradicted, Crosswalk, CrosswalkReview,
    DecidedPair, Evidence, OffWindowMove, OfficialLink, PairingInputs, PairingResult, ReviewItem,
    StewardContradiction, TableRow,
};
use crate::legal_dong_code_change_stage::{
    is_withdrawn, read_pairs_in_force, withdrawn_pairs, ChangeRow, PAIR, STEWARD_SOURCE,
    SUPERSESSION,
};

/// The source of a supersession row: the official evidence that withdrew the pair.
const OFFICIAL_SOURCE: &str = "official:parcel-history";
/// The change key of a dated copy of an undated steward pair.
const DATED_SUFFIX: &str = "|dated";

/// What a run reads.
#[derive(Clone, Copy, Debug)]
pub struct PlanInputs<'a> {
    /// The code.go.kr full table.
    pub rows: &'a [TableRow],
    /// The change table as recorded, in its order.
    pub recorded: &'a [ChangeRow],
    /// The contract's `pairing.jibun_overlap_min_share`.
    pub min_share: f64,
    /// The contract's `pairing.land_match`.
    pub land_tolerance: (f64, f64),
    /// The 시도 the cadastral parcel set carries.
    pub cadastral: &'a BTreeSet<&'a str>,
    /// This run's `derivation_run_id`.
    pub derivation_run_id: &'a str,
    /// The run's time, every new row's `recorded_at_utc`.
    pub now: DateTime<Utc>,
    /// The 지번 evidence.
    pub jibun: &'a Evidence,
    /// The official parcel-number history; `None` leaves that step off.
    pub official_links: Option<&'a [OfficialLink]>,
}

/// An item of the run's steward list: the pairing's, then the crosswalk's.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum PlanReview {
    /// From the pairing.
    Pairing(ReviewItem),
    /// From the crosswalk.
    Crosswalk(CrosswalkReview),
}

impl PlanReview {
    const fn status(&self) -> &str {
        match self {
            Self::Pairing(
                ReviewItem::Pair { status, .. }
                | ReviewItem::OfficialOffWindow { status, .. }
                | ReviewItem::OfficialContradictsSteward { status, .. },
            ) => status.as_str(),
            Self::Crosswalk(_) => "steward",
        }
    }
}

/// A withdrawn pair, as the summary lists it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SupersededPair {
    /// The code before.
    pub old_code: String,
    /// The code the withdrawn pair named.
    pub new_code: String,
    /// The withdrawn pair's evidence.
    pub source: String,
    /// The codes the official evidence names.
    pub official_targets: Vec<String>,
    /// `dong_level` or `parcel_level`.
    pub kind: String,
}

/// The run's counts, for the summary.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanCounts {
    /// Rows of the full table.
    pub table_rows: usize,
    /// Pairs the pairing accepted, recorded ones included.
    pub pairs: usize,
    /// {rule verdict: pairs}.
    pub pairs_by_evidence: BTreeMap<String, usize>,
    /// What the 지번 step read.
    pub jibun_evidence: String,
    /// Rows to append.
    pub fresh_changes: usize,
    /// 시군구 crosswalk entries.
    pub crosswalk_entries: usize,
    /// The governed 시도.
    pub governed_sido: Vec<String>,
    /// Items on the steward list.
    pub review_items: usize,
    /// {status: items}.
    pub review_by_status: BTreeMap<String, usize>,
    /// {시도: awaiting items}.
    pub awaiting_by_sido: BTreeMap<String, usize>,
    /// {what they wait for: awaiting items}.
    pub awaiting_by_evidence: BTreeMap<String, usize>,
    /// {old code: parcels official rows move outside its decisive move}.
    pub official_partial_moves: BTreeMap<String, usize>,
    /// {old code: decisive official evidence dated outside its window}.
    pub official_off_window_decisive: BTreeMap<String, Vec<OffWindowMove>>,
    /// Recorded inferences this run withdrew.
    pub superseded_pairs: Vec<SupersededPair>,
    /// This run's inferences official evidence decided otherwise.
    pub official_overruled_inferences: Vec<Contradicted>,
    /// Steward pairs official evidence contradicts.
    pub steward_contradicted_by_official: BTreeMap<String, StewardContradiction>,
}

/// Everything one run decides.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    /// The change rows not yet recorded, in the order they are appended.
    pub fresh_changes: Vec<ChangeRow>,
    /// The crosswalk of the change table with them appended.
    pub crosswalk: Crosswalk,
    /// The steward list.
    pub review: Vec<PlanReview>,
    /// The counts.
    pub counts: PlanCounts,
}

/// `kind|source|old|new`.
fn change_key(kind: &str, source: &str, old: &str, new: &str) -> String {
    format!("{kind}|{source}|{old}|{new}")
}

/// A field as the change table stores it: blank is null.
fn non_blank(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

/// The fields of a change row beyond its kind, source and codes.
pub(super) struct RowFields<'f> {
    pub(super) level: Option<String>,
    pub(super) effective_date: &'f str,
    pub(super) rule_verdict: Option<String>,
    pub(super) detail: &'f str,
}

/// One change row of this run.
pub(super) fn change_row(
    kind: &str,
    source: &str,
    old: &str,
    new: &str,
    derivation_run_id: &str,
    now: DateTime<Utc>,
    fields: RowFields<'_>,
) -> ChangeRow {
    ChangeRow {
        change_key: change_key(kind, source, old, new),
        kind: kind.to_owned(),
        old_code: non_blank(old),
        new_code: non_blank(new),
        level: fields.level,
        effective_date: non_blank(fields.effective_date),
        source: source.to_owned(),
        rule_verdict: fields.rule_verdict,
        detail: non_blank(fields.detail),
        derivation_run_id: derivation_run_id.to_owned(),
        recorded_at_utc: now,
    }
}

/// JSON as Python's `json.dumps(value, ensure_ascii=False, sort_keys=True)` writes it: `, ` and
/// `: ` between items, non-ASCII as is, every object's keys sorted (through [`serde_json::Value`],
/// whose maps are sorted here).
pub(super) fn python_json(value: &impl Serialize) -> anyhow::Result<String> {
    struct PythonSeparators;
    impl serde_json::ser::Formatter for PythonSeparators {
        fn begin_array_value<W: ?Sized + io::Write>(
            &mut self,
            writer: &mut W,
            first: bool,
        ) -> io::Result<()> {
            if first {
                Ok(())
            } else {
                writer.write_all(b", ")
            }
        }
        fn begin_object_key<W: ?Sized + io::Write>(
            &mut self,
            writer: &mut W,
            first: bool,
        ) -> io::Result<()> {
            if first {
                Ok(())
            } else {
                writer.write_all(b", ")
            }
        }
        fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
            writer.write_all(b": ")
        }
    }
    let mut out = Vec::new();
    serde_json::to_value(value)?.serialize(&mut serde_json::Serializer::with_formatter(
        &mut out,
        PythonSeparators,
    ))?;
    Ok(String::from_utf8(out)?)
}

/// The audit record of a supersession row.
#[derive(Serialize)]
struct SupersessionDetail<'d> {
    evidence: &'d Against,
    reason: &'static str,
    superseded_by: Vec<String>,
    superseded_source: &'d str,
    supersedes: String,
}

/// Every pair in force in the change table, with its source: they stand until official evidence
/// of the same change supersedes one.
fn decided_pairs(recorded: &[ChangeRow]) -> Vec<DecidedPair> {
    let withdrawn = withdrawn_pairs(recorded);
    recorded
        .iter()
        .filter(|row| row.kind == PAIR && !is_withdrawn(row, &withdrawn))
        .map(|row| DecidedPair {
            old_code: row.old_code.clone().unwrap_or_default(),
            new_code: row.new_code.clone().unwrap_or_default(),
            source: row.source.clone(),
            rule_verdict: Some(row.rule_verdict.clone().unwrap_or_default()),
            detail: Some(row.detail.clone().unwrap_or_default()),
        })
        .collect()
}

/// One supersession row per recorded derived pair the official evidence withdrew.
fn supersession_rows(
    result: &PairingResult,
    inputs: &PlanInputs<'_>,
) -> anyhow::Result<Vec<ChangeRow>> {
    let mut standing: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for pair in &result.pairs {
        standing.entry(&pair.old_code).or_default().push(change_key(
            PAIR,
            &pair.source,
            &pair.old_code,
            &pair.new_code,
        ));
    }
    let mut rows = Vec::new();
    for item in &result.superseded {
        let (old, new) = (item.old_code.as_str(), item.new_code.as_str());
        let mut superseded_by = standing.get(old).cloned().unwrap_or_default();
        superseded_by.sort();
        let detail = python_json(&SupersessionDetail {
            evidence: &item.against,
            reason: "official_evidence_of_the_same_change",
            superseded_by,
            superseded_source: &item.source,
            supersedes: change_key(PAIR, &item.source, old, new),
        })?;
        let fields = RowFields {
            level: Some(code_level(old).to_owned()),
            effective_date: item.effective_date.as_deref().unwrap_or_default(),
            rule_verdict: Some("superseded".to_owned()),
            detail: &detail,
        };
        rows.push(change_row(
            SUPERSESSION,
            OFFICIAL_SOURCE,
            old,
            new,
            inputs.derivation_run_id,
            inputs.now,
            fields,
        ));
    }
    Ok(rows)
}

/// A dated copy of every recorded steward pair stored without an effective date, under its own key.
fn dated_steward_corrections(
    inputs: &PlanInputs<'_>,
    known: &mut BTreeSet<String>,
) -> Vec<ChangeRow> {
    let abolished: BTreeMap<&str, &str> = inputs
        .rows
        .iter()
        .map(|row| (row.region_cd.as_str(), row.abolished_date.as_str()))
        .collect();
    let mut out = Vec::new();
    for row in inputs.recorded {
        if row.kind != PAIR
            || row
                .effective_date
                .as_deref()
                .is_some_and(|day| !day.is_empty())
            || !row.source.starts_with(STEWARD_SOURCE)
        {
            continue;
        }
        let old = row.old_code.as_deref().unwrap_or_default();
        let day = abolished.get(old).copied().unwrap_or_default();
        let key = format!("{}{DATED_SUFFIX}", row.change_key);
        if day.is_empty() || known.contains(&key) {
            continue;
        }
        known.insert(key.clone());
        let fields = RowFields {
            level: row.level.clone(),
            effective_date: day,
            rule_verdict: row.rule_verdict.clone(),
            detail: row.detail.as_deref().unwrap_or_default(),
        };
        let new = row.new_code.as_deref().unwrap_or_default();
        out.push(ChangeRow {
            change_key: key,
            ..change_row(
                PAIR,
                &row.source,
                old,
                new,
                inputs.derivation_run_id,
                inputs.now,
                fields,
            )
        });
    }
    out
}

/// What the 지번 step read: off, one pair, or the edition pairs and how many wait.
fn evidence_label(jibun: &Evidence) -> String {
    match jibun {
        Evidence::Off => "off".to_owned(),
        Evidence::Jibun(evidence) => evidence.label.clone(),
        Evidence::Editions { by_code, awaiting } => {
            let pairs: BTreeSet<&str> = by_code
                .values()
                .map(|evidence| evidence.label.as_str())
                .collect();
            let pairs = if pairs.is_empty() {
                "none".to_owned()
            } else {
                pairs.into_iter().collect::<Vec<_>>().join(", ")
            };
            format!("editions[{pairs}] awaiting={}", awaiting.len())
        }
    }
}

/// The awaiting items by 시도 and by what they wait for.
fn awaiting_counts(review: &[PlanReview]) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let mut by_sido: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_evidence: BTreeMap<String, usize> = BTreeMap::new();
    for item in review {
        if let PlanReview::Pairing(ReviewItem::Pair {
            status,
            old_code,
            waiting_for,
            jibun,
            ..
        }) = item
        {
            if status != "awaiting_data" {
                continue;
            }
            *by_sido
                .entry(old_code.get(..2).unwrap_or(old_code).to_owned())
                .or_default() += 1;
            let what = [waiting_for, jibun]
                .into_iter()
                .find(|what| !what.is_empty())
                .map_or("unknown", String::as_str);
            *by_evidence.entry(what.to_owned()).or_default() += 1;
        }
    }
    (by_sido, by_evidence)
}

/// The 시군구 crosswalk of change rows `rows` and the crosswalk's steward items.
///
/// Their pairs in force come through `pair_rows` in `connection` (a scratch table `plan_changes` is
/// left there). A run reads it of the table with its fresh rows, and again of the table read back
/// after the append.
///
/// # Errors
/// A `DuckDB` failure.
pub fn crosswalk_of_changes<'r>(
    connection: &duckdb::Connection,
    rows: impl Iterator<Item = &'r ChangeRow>,
    cadastral: &BTreeSet<&str>,
) -> anyhow::Result<(Crosswalk, Vec<CrosswalkReview>)> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE plan_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, \
         level VARCHAR, effective_date VARCHAR, source VARCHAR)",
    )?;
    {
        let mut appender = connection.appender("plan_changes")?;
        for row in rows {
            appender.append_row(duckdb::params![
                row.kind,
                row.old_code,
                row.new_code,
                row.level,
                row.effective_date,
                row.source
            ])?;
        }
    }
    Ok(sigungu_crosswalk(
        &read_pairs_in_force(connection, "plan_changes", "true")?,
        cadastral,
    ))
}

/// Everything one run decides. The crosswalk reads the pairs in force of the recorded rows and the
/// fresh ones through `pair_rows` in `connection` (a scratch table `plan_changes` is left there).
///
/// # Errors
/// A 폐지일 that is not a day, or a `DuckDB` failure.
#[allow(clippy::too_many_lines)] // the Python's one function, step by step
pub fn plan_derivation(
    connection: &duckdb::Connection,
    inputs: &PlanInputs<'_>,
) -> anyhow::Result<Plan> {
    let decided = decided_pairs(inputs.recorded);
    let result = pair_changes(
        inputs.rows,
        PairingInputs {
            decided: &decided,
            jibun: inputs.jibun,
            official_links: inputs.official_links,
            min_share: inputs.min_share,
            land_tolerance: inputs.land_tolerance,
        },
    )?;
    let mut known: BTreeSet<String> = inputs
        .recorded
        .iter()
        .map(|row| row.change_key.clone())
        .collect();
    let mut fresh = Vec::new();
    let candidates = result.pairs.iter().map(|pair| {
        let fields = RowFields {
            level: Some(pair.level.clone()),
            effective_date: &pair.effective_date,
            rule_verdict: Some(pair.rule_verdict.clone()),
            detail: &pair.detail,
        };
        change_row(
            PAIR,
            &pair.source,
            &pair.old_code,
            &pair.new_code,
            inputs.derivation_run_id,
            inputs.now,
            fields,
        )
    });
    for row in candidates
        .collect::<Vec<_>>()
        .into_iter()
        .chain(supersession_rows(&result, inputs)?)
    {
        if known.insert(row.change_key.clone()) {
            fresh.push(row);
        }
    }
    fresh.extend(dated_steward_corrections(inputs, &mut known));

    let (crosswalk, crosswalk_review) = crosswalk_of_changes(
        connection,
        inputs.recorded.iter().chain(&fresh),
        inputs.cadastral,
    )?;

    let review: Vec<PlanReview> = result
        .review
        .iter()
        .cloned()
        .map(PlanReview::Pairing)
        .chain(crosswalk_review.into_iter().map(PlanReview::Crosswalk))
        .collect();
    let mut pairs_by_evidence: BTreeMap<String, usize> = BTreeMap::new();
    for pair in &result.pairs {
        *pairs_by_evidence
            .entry(pair.rule_verdict.clone())
            .or_default() += 1;
    }
    let mut review_by_status: BTreeMap<String, usize> = BTreeMap::new();
    for item in &review {
        *review_by_status
            .entry(item.status().to_owned())
            .or_default() += 1;
    }
    let (awaiting_by_sido, awaiting_by_evidence) = awaiting_counts(&review);
    let counts = PlanCounts {
        table_rows: inputs.rows.len(),
        pairs: result.pairs.len(),
        pairs_by_evidence,
        jibun_evidence: evidence_label(inputs.jibun),
        fresh_changes: fresh.len(),
        crosswalk_entries: crosswalk.sigungu.len(),
        governed_sido: crosswalk
            .sido
            .iter()
            .map(|sido| sido.new_code.clone())
            .collect(),
        review_items: review.len(),
        review_by_status,
        awaiting_by_sido,
        awaiting_by_evidence,
        official_partial_moves: result.official_partial_moves.clone(),
        official_off_window_decisive: result.official_off_window_decisive.clone(),
        superseded_pairs: result
            .superseded
            .iter()
            .map(|item| SupersededPair {
                old_code: item.old_code.clone(),
                new_code: item.new_code.clone(),
                source: item.source.clone(),
                official_targets: item.against.official_targets.clone(),
                kind: item.against.kind.clone(),
            })
            .collect(),
        official_overruled_inferences: result.overruled.clone(),
        steward_contradicted_by_official: result.steward_contradicted.clone(),
    };
    Ok(Plan {
        fresh_changes: fresh,
        crosswalk,
        review,
        counts,
    })
}
