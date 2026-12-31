//! Old code → new code for every code the table has abolished (`code_go_kr_legal_dong.pair_changes`).
//!
//! The order is the evidence's strength for what it can see: 0. a pair the change table already
//! records stands (a derived one official evidence contradicts is withdrawn); 1. date + name;
//! 2. the official parcel-number history, which decides before 3. the 지번 sets; 4. a 시군구 or
//! 시도 rolls up from its 동·리; 5. date + name between a 동 and a 리. Steps repeat until nothing
//! changes; whatever is left goes on the review list. The Python docstring of the same name is the
//! long form of rules 0 to 4.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Context as _;
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::legal_dong_code_change_stage::STEWARD_SOURCE;
use crate::legal_dong_code_snapshot_stage::{ABOLISHED, EXISTS};

/// A parcel as the 지번 step compares it across editions: (지목, area in m²).
pub type Land = (String, f64);

/// The levels of a code, top-down.
const LEVELS: [&str; 4] = ["sido", "sigungu", "eupmyeondong", "ri"];
/// The levels parcels are numbered under (`legal_dong_code_change_views.LEAF_LEVELS`).
const LEAF_LEVELS: [&str; 2] = ["eupmyeondong", "ri"];
/// A pair from these sources is an inference: official evidence of the same change supersedes it.
const DERIVED_SOURCES: [&str; 2] = ["derived:parcel-jibun:", "derived:code-go-kr:date+name:"];
/// The sources the parcel lineage reads a 동 pair from.
const LINEAGE_PAIR_SOURCES: [&str; 2] = ["official:", "derived:code-go-kr:"];
const OFFICIAL_HISTORY_MISSING: &str =
    "the official parcel-number history (필지고유번호변동연혁), not collected";

/// A row of the code.go.kr full table, as `parse_full_table_html` gives it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TableRow {
    /// The 10-digit 법정동 code.
    pub region_cd: String,
    /// `존재` or `폐지`.
    pub status: String,
    /// 생성일 `YYYYMMDD`, `""` when the table gives none.
    pub created_date: String,
    /// 폐지일 `YYYYMMDD`, `""` when the table gives none.
    pub abolished_date: String,
    /// The full name, its parts separated by spaces.
    pub full_name: String,
    /// 상위지역코드, blank where the site leaves it so.
    pub parent_cd: String,
}

/// A pair the change table already records (`decided_pairs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DecidedPair {
    /// The code before.
    pub old_code: String,
    /// The code after.
    pub new_code: String,
    /// Its evidence.
    pub source: String,
    /// The verdict it was recorded with, if any.
    pub rule_verdict: Option<String>,
    /// Its detail, if any.
    pub detail: Option<String>,
}

/// The parcels each 법정동 held in a snapshot before the change and one after:
/// {code: {lot: its [`Land`]}}. `label` names the pair in the source.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct JibunEvidence {
    /// The earlier snapshot.
    pub before: BTreeMap<String, BTreeMap<String, Land>>,
    /// The later snapshot.
    pub after: BTreeMap<String, BTreeMap<String, Land>>,
    /// The snapshot pair's name in a pair's source.
    pub label: String,
}

/// The 지번 evidence a run reads.
#[derive(Clone, Debug)]
pub enum Evidence {
    /// The 지번 step is off.
    Off,
    /// One snapshot pair for every code.
    Jibun(JibunEvidence),
    /// Each abolished 동·리's own snapshot pair; a code whose pair is not held waits in `awaiting`
    /// with the edition it needs named.
    Editions {
        /// {code: its snapshot pair}, one pair shared by its codes.
        by_code: BTreeMap<String, Arc<JibunEvidence>>,
        /// {code: the edition it waits for}.
        awaiting: BTreeMap<String, String>,
    },
}

/// A 필지고유번호변동연혁 row: (old PNU, new PNU, 토지이동일자 `YYYYMMDD`).
pub type OfficialLink = (String, String, String);

/// What `pair_changes` reads besides the table.
#[derive(Clone, Copy, Debug)]
pub struct PairingInputs<'a> {
    /// The pairs the change table already records.
    pub decided: &'a [DecidedPair],
    /// The 지번 evidence.
    pub jibun: &'a Evidence,
    /// The official parcel-number history of the pairing window; `None` leaves that step off.
    pub official_links: Option<&'a [OfficialLink]>,
    /// The contract's `pairing.jibun_overlap_min_share`.
    pub min_share: f64,
    /// The contract's `pairing.land_match`: (relative, absolute m²).
    pub land_tolerance: (f64, f64),
}

/// A pair this run accepts.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Pair {
    /// The code before.
    pub old_code: String,
    /// The code after.
    pub new_code: String,
    /// The old code's level.
    pub level: String,
    /// The new code's 생성일.
    pub effective_date: String,
    /// Its evidence.
    pub source: String,
    /// Which step accepted it.
    pub rule_verdict: String,
    /// What that step saw.
    pub detail: String,
}

/// Decisive official evidence of a change, held against a pair that names another code.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Against {
    /// The codes the evidence moves the old code into.
    pub official_targets: Vec<String>,
    /// `dong_level` or `parcel_level`.
    pub kind: String,
    /// The days of the old code's change window.
    pub changed_on: Vec<String>,
}

/// A pair set against official evidence: a withdrawn recorded pair, or this run's inference.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Contradicted {
    /// The code before.
    pub old_code: String,
    /// The code the pair named.
    pub new_code: String,
    /// The pair's evidence.
    pub source: String,
    /// The old code's 폐지일 (a withdrawn pair only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_date: Option<String>,
    /// The official evidence.
    #[serde(flatten)]
    pub against: Against,
}

/// A steward's pair official evidence contradicts: it stands, and a person looks again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StewardContradiction {
    /// The steward's new code.
    pub steward_pair: String,
    /// The steward's source.
    pub steward_source: String,
    /// The official evidence.
    #[serde(flatten)]
    pub against: Against,
}

/// Decisive official evidence dated outside a code's change window, naming a code its pair does not.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct OffWindowMove {
    /// The code it moves the old code into.
    pub new: String,
    /// Its 토지이동일자.
    pub changed_on: String,
    /// `dong_level` or `parcel_level`.
    pub kind: String,
    /// The share of the old code's parcels it moves, to four places; `None` for a 동-level row.
    pub share: Option<f64>,
}

/// An item of the steward list.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ReviewItem {
    /// A code no step settled (`kind` `pair`).
    Pair {
        /// Always `pair`.
        kind: String,
        /// The code.
        old_code: String,
        /// Its level.
        level: String,
        /// `awaiting_data`, `split` or `steward`.
        status: String,
        /// `ambiguous_name_match` or `no_candidate`.
        reason: String,
        /// The name rule's candidates and the 지번 step's best.
        candidates: Vec<String>,
        /// What the 지번 step and the official history saw.
        jibun: String,
        /// {code: how much of it went there}.
        split_into: BTreeMap<String, usize>,
        /// The evidence an `awaiting_data` item waits for.
        waiting_for: String,
        /// Its 폐지일.
        as_of: String,
        /// Its full name.
        name: String,
    },
    /// Decisive official evidence dated outside the change window disagrees with the pair.
    OfficialOffWindow {
        /// Always `official_off_window`.
        kind: String,
        /// The code.
        old_code: String,
        /// Its level.
        level: String,
        /// Always `official_disagrees_off_window`.
        status: String,
        /// The codes its pairs name.
        paired_with: Vec<String>,
        /// The evidence.
        official: Vec<OffWindowMove>,
        /// Its 폐지일.
        as_of: String,
        /// Its full name.
        name: String,
    },
    /// Official evidence contradicts a steward's pair.
    OfficialContradictsSteward {
        /// Always `official_contradicts_steward`.
        kind: String,
        /// The code.
        old_code: String,
        /// Its level.
        level: String,
        /// Always `official_contradicts_steward`.
        status: String,
        /// The steward's new code.
        steward_pair: String,
        /// The steward's source.
        steward_source: String,
        /// The evidence.
        official: Against,
        /// Its 폐지일.
        as_of: String,
        /// Its full name.
        name: String,
    },
}

/// What one pairing decides.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PairingResult {
    /// The accepted pairs, in the order they were accepted.
    pub pairs: Vec<Pair>,
    /// The steward list.
    pub review: Vec<ReviewItem>,
    /// {old code: how many of its parcels official parcel rows move outside its decisive move}.
    pub official_partial_moves: BTreeMap<String, usize>,
    /// {old code: decisive official evidence dated outside its change window}.
    pub official_off_window_decisive: BTreeMap<String, Vec<OffWindowMove>>,
    /// Recorded derived pairs official evidence withdraws.
    pub superseded: Vec<Contradicted>,
    /// This run's inferences official evidence decided otherwise.
    pub overruled: Vec<Contradicted>,
    /// {old code: the steward pair and the official evidence against it}.
    pub steward_contradicted: BTreeMap<String, StewardContradiction>,
}

/// sido, sigungu, eupmyeondong or ri, from which parts of the 10-digit code are zero.
#[must_use]
pub fn code_level(code: &str) -> &'static str {
    if code.get(2..) == Some("00000000") {
        "sido"
    } else if code.get(5..) == Some("00000") {
        "sigungu"
    } else if code.get(8..) == Some("00") {
        "eupmyeondong"
    } else {
        "ri"
    }
}

fn level_index(code: &str) -> usize {
    let level = code_level(code);
    LEVELS
        .iter()
        .position(|known| *known == level)
        .unwrap_or(LEVELS.len())
}

pub(super) fn is_leaf(code: &str) -> bool {
    LEAF_LEVELS.contains(&code_level(code))
}

/// The first `digits` characters of a code (all of it when shorter).
fn head(code: &str, digits: usize) -> &str {
    code.get(..digits).unwrap_or(code)
}

/// The rest of a code after `digits` characters (`""` when shorter).
fn tail(code: &str, digits: usize) -> &str {
    code.get(digits..).unwrap_or("")
}

/// The row's 상위지역코드, or the code above it by structure where the site leaves it blank.
fn parent_code(row: &TableRow) -> String {
    if row.parent_cd.len() == 10 && row.parent_cd.bytes().all(|byte| byte.is_ascii_digit()) {
        return row.parent_cd.clone();
    }
    let code = row.region_cd.as_str();
    match code_level(code) {
        "sido" => "0000000000".to_owned(),
        "sigungu" => format!("{}00000000", head(code, 2)),
        "eupmyeondong" => format!("{}00000", head(code, 5)),
        _ => format!("{}00", head(code, 8)),
    }
}

/// The name the date + name rule matches a code on: the last part of its full name; a 시도's is
/// empty (a merger renames the 시도, never what lies under it).
fn own_name(row: &TableRow) -> &str {
    if code_level(&row.region_cd) == "sido" {
        return "";
    }
    row.full_name.split_whitespace().last().unwrap_or("")
}

/// Whether `code` lies below `ancestor` in the code's own digits.
fn under(code: &str, ancestor: &str) -> bool {
    let width = match code_level(ancestor) {
        "sido" => 2,
        "sigungu" => 5,
        "eupmyeondong" => 8,
        _ => return false,
    };
    code != ancestor && head(code, width) == head(ancestor, width)
}

fn parent_at(code: &str, level: &str) -> String {
    if level == "sido" {
        format!("{}00000000", head(code, 2))
    } else {
        format!("{}00000", head(code, 5))
    }
}

/// A 필지고유번호변동연혁 row that moves a whole 법정동: the 10-digit code and nine zeros.
fn is_dong_level_link(pnu: &str) -> bool {
    pnu.len() == 19 && tail(pnu, 10) == "000000000"
}

/// {old: new} where the old code has one candidate and that candidate is no other code's.
fn one_to_one(candidates: &BTreeMap<String, BTreeSet<String>>) -> BTreeMap<String, String> {
    let mut claimed: BTreeMap<&str, usize> = BTreeMap::new();
    for news in candidates.values() {
        for new in news {
            *claimed.entry(new).or_default() += 1;
        }
    }
    candidates
        .iter()
        .filter_map(|(old, news)| match news.first() {
            Some(new) if news.len() == 1 && claimed.get(new.as_str()) == Some(&1) => {
                Some((old.clone(), new.clone()))
            }
            _ => None,
        })
        .collect()
}

/// A share as the review and the pairs write it, and as Python's `round(share, 4)` keeps it.
fn round4(share: f64) -> f64 {
    format!("{share:.4}").parse().unwrap_or(share)
}

/// The evidence of a code no snapshot pair names and none waits for: it held no parcels.
static NO_PARCELS: JibunEvidence = JibunEvidence {
    before: BTreeMap::new(),
    after: BTreeMap::new(),
    label: String::new(),
};

/// The run's state: the Python function's closures, as methods over one struct.
struct Pairing<'a> {
    inputs: PairingInputs<'a>,
    by_code: BTreeMap<&'a str, &'a TableRow>,
    alive: BTreeSet<&'a str>,
    /// {(생성일, level, own name): the codes}.
    created: BTreeMap<(&'a str, &'static str, &'a str), Vec<&'a str>>,
    /// {폐지일: the day after}, for every 폐지일 of the table.
    next_day: BTreeMap<&'a str, String>,
    decided_by_old: BTreeMap<String, Vec<&'a DecidedPair>>,
    links_by_old: BTreeMap<String, BTreeMap<String, usize>>,
    linked_lots: BTreeMap<String, BTreeSet<String>>,
    dong_links_by_old: BTreeMap<String, BTreeSet<String>>,
    /// {old code: [(old lot, or "" for a 동-level row; new code; 토지이동일자)]}.
    dated_by_old: BTreeMap<String, Vec<(String, String, String)>>,
    olds: BTreeSet<String>,
    leaves_under: BTreeMap<String, Vec<String>>,
    successors: BTreeMap<String, BTreeSet<String>>,
    lineage_held: BTreeSet<String>,
    result: PairingResult,
    weight: BTreeMap<String, usize>,
    newly: BTreeMap<usize, BTreeSet<String>>,
    overruled: BTreeMap<(String, String, String), Contradicted>,
    answered_by_name: BTreeSet<String>,
}

/// Every code the table has abolished, paired old → new, and what no step settled.
///
/// # Errors
/// A 폐지일 that is not a `YYYYMMDD` day.
pub fn pair_changes(rows: &[TableRow], inputs: PairingInputs<'_>) -> anyhow::Result<PairingResult> {
    let mut pairing = Pairing::new(rows, inputs)?;
    pairing.run();
    Ok(pairing.finish())
}

impl<'a> Pairing<'a> {
    #[allow(clippy::too_many_lines)] // the Python's setup, one index per statement
    fn new(rows: &'a [TableRow], inputs: PairingInputs<'a>) -> anyhow::Result<Self> {
        let by_code: BTreeMap<&str, &TableRow> = rows
            .iter()
            .map(|row| (row.region_cd.as_str(), row))
            .collect();
        let alive = by_code
            .iter()
            .filter(|(_, row)| row.status == EXISTS)
            .map(|(code, _)| *code)
            .collect();
        let mut created: BTreeMap<(&str, &'static str, &str), Vec<&str>> = BTreeMap::new();
        let mut next_day = BTreeMap::new();
        for row in rows {
            if !row.created_date.is_empty() {
                created
                    .entry((
                        row.created_date.as_str(),
                        code_level(&row.region_cd),
                        own_name(row),
                    ))
                    .or_default()
                    .push(row.region_cd.as_str());
            }
            if !row.abolished_date.is_empty() && !next_day.contains_key(row.abolished_date.as_str())
            {
                let day = NaiveDate::parse_from_str(&row.abolished_date, "%Y%m%d").with_context(
                    || {
                        format!(
                            "{}: 폐지일 {:?} is not a day",
                            row.region_cd, row.abolished_date
                        )
                    },
                )?;
                next_day.insert(
                    row.abolished_date.as_str(),
                    (day + Duration::days(1)).format("%Y%m%d").to_string(),
                );
            }
        }
        let mut decided_by_old: BTreeMap<String, Vec<&DecidedPair>> = BTreeMap::new();
        for pair in inputs.decided {
            decided_by_old
                .entry(pair.old_code.clone())
                .or_default()
                .push(pair);
        }
        let mut links_by_old: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        let mut linked_lots: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut dong_links_by_old: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut dated_by_old: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
        for (old_pnu, new_pnu, changed_on) in inputs.official_links.unwrap_or_default() {
            let (old, new) = (head(old_pnu, 10).to_owned(), head(new_pnu, 10).to_owned());
            if old == new {
                continue;
            }
            let whole = is_dong_level_link(old_pnu) && is_dong_level_link(new_pnu);
            let lot = if whole { "" } else { tail(old_pnu, 10) };
            dated_by_old.entry(old.clone()).or_default().push((
                lot.to_owned(),
                new.clone(),
                changed_on.clone(),
            ));
            if whole {
                dong_links_by_old.entry(old).or_default().insert(new);
            } else {
                *links_by_old
                    .entry(old.clone())
                    .or_default()
                    .entry(new)
                    .or_default() += 1;
                linked_lots.entry(old).or_default().insert(lot.to_owned());
            }
        }
        let abolished: BTreeSet<String> = rows
            .iter()
            .filter(|row| row.status == ABOLISHED && !row.abolished_date.is_empty())
            .map(|row| row.region_cd.clone())
            .collect();
        let mut leaves_under: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for code in abolished.iter().filter(|code| is_leaf(code)) {
            leaves_under
                .entry(format!("{}00000000", head(code, 2)))
                .or_default()
                .push(code.clone());
            leaves_under
                .entry(format!("{}00000", head(code, 5)))
                .or_default()
                .push(code.clone());
        }
        let olds = abolished
            .into_iter()
            .chain(decided_by_old.keys().cloned())
            .collect();
        Ok(Self {
            inputs,
            by_code,
            alive,
            created,
            next_day,
            decided_by_old,
            links_by_old,
            linked_lots,
            dong_links_by_old,
            dated_by_old,
            olds,
            leaves_under,
            successors: BTreeMap::new(),
            lineage_held: BTreeSet::new(),
            result: PairingResult::default(),
            weight: BTreeMap::new(),
            newly: BTreeMap::new(),
            overruled: BTreeMap::new(),
            answered_by_name: BTreeSet::new(),
        })
    }

    fn row(&self, code: &str) -> Option<&'a TableRow> {
        self.by_code.get(code).copied()
    }

    fn abolished_date(&self, code: &str) -> String {
        self.row(code)
            .map(|row| row.abolished_date.clone())
            .unwrap_or_default()
    }

    fn accept(&mut self, old: &str, new: &str, source: &str, verdict: &str, detail: &str) {
        self.successors
            .entry(old.to_owned())
            .or_default()
            .insert(new.to_owned());
        if LINEAGE_PAIR_SOURCES
            .iter()
            .any(|prefix| source.starts_with(prefix))
        {
            self.lineage_held.insert(old.to_owned());
        }
        self.result.pairs.push(Pair {
            old_code: old.to_owned(),
            new_code: new.to_owned(),
            level: code_level(old).to_owned(),
            effective_date: self
                .row(new)
                .map(|row| row.created_date.clone())
                .unwrap_or_default(),
            source: source.to_owned(),
            rule_verdict: verdict.to_owned(),
            detail: detail.to_owned(),
        });
    }

    fn named(&self, old: &str) -> bool {
        self.row(old)
            .is_some_and(|row| row.status == ABOLISHED && !row.abolished_date.is_empty())
    }

    /// Whether `new` lies under `old`'s parent, or a code the pairs carry that parent to.
    fn in_parent_scope(&self, old: &str, new: &str) -> bool {
        let (Some(old_row), Some(new_row)) = (self.row(old), self.row(new)) else {
            return false;
        };
        let (parent, new_parent) = (parent_code(old_row), parent_code(new_row));
        new_parent == parent
            || self
                .successors
                .get(&parent)
                .is_some_and(|news| news.contains(&new_parent))
    }

    /// The date + name rule's candidates for `old` inside one scope: the parent scope, or (`sido`)
    /// its 시도 and every 시도 the pairs carry it onto.
    fn name_candidates(&self, old: &str, sido: bool) -> BTreeSet<String> {
        let Some(row) = self.row(old) else {
            return BTreeSet::new();
        };
        let sidos = if sido {
            self.sido_scope(old)
        } else {
            BTreeSet::new()
        };
        let key = (row.abolished_date.as_str(), code_level(old), own_name(row));
        self.created
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|new| **new != old)
            .filter(|new| {
                if sido {
                    sidos.contains(head(new, 2))
                } else {
                    self.in_parent_scope(old, new)
                }
            })
            .map(|new| (*new).to_owned())
            .collect()
    }

    /// Whether the date + name rule also looks in `old`'s 시도 (a 시군구 or a 읍면동; a 리's name
    /// repeats across a 시도).
    fn has_sido_scope(old: &str) -> bool {
        matches!(code_level(old), "sigungu" | "eupmyeondong")
    }

    fn narrowest_candidates(&self, old: &str) -> Vec<String> {
        if !self.named(old) {
            return Vec::new();
        }
        let parent = self.name_candidates(old, false);
        if !parent.is_empty() {
            return parent.into_iter().collect();
        }
        if Self::has_sido_scope(old) {
            return self.name_candidates(old, true).into_iter().collect();
        }
        Vec::new()
    }

    /// The 지번 evidence `code` is judged on, or (None, why it has none).
    fn evidence(&self, code: &str) -> (Option<&'a JibunEvidence>, String) {
        match self.inputs.jibun {
            Evidence::Off => (None, "jibun evidence off".to_owned()),
            Evidence::Jibun(evidence) => (Some(evidence), String::new()),
            Evidence::Editions { by_code, awaiting } => {
                if let Some(evidence) = by_code.get(code) {
                    return (Some(evidence.as_ref()), String::new());
                }
                if let Some(why) = awaiting.get(code) {
                    return (None, why.clone());
                }
                let waiting: Vec<&String> =
                    awaiting.keys().filter(|leaf| under(leaf, code)).collect();
                waiting.first().map_or_else(
                    || (Some(&NO_PARCELS), String::new()),
                    |first| {
                        let why = &awaiting[*first];
                        (None, format!("{} codes below wait: {why}", waiting.len()))
                    },
                )
            }
        }
    }

    fn newly_held(&mut self, evidence: &'a JibunEvidence) -> BTreeSet<String> {
        let key = std::ptr::from_ref(evidence).addr();
        if !self.newly.contains_key(&key) {
            let held = evidence
                .after
                .keys()
                .filter(|code| {
                    !evidence.before.contains_key(*code) && self.alive.contains(code.as_str())
                })
                .cloned()
                .collect();
            self.newly.insert(key, held);
        }
        self.newly.get(&key).cloned().unwrap_or_default()
    }

    /// The 시도 a successor of `old` may lie in: its own, and every 시도 the pairs carry it onto.
    fn sido_scope(&self, old: &str) -> BTreeSet<String> {
        let mut scope = BTreeSet::new();
        let mut todo = vec![head(old, 2).to_owned()];
        while let Some(sido) = todo.pop() {
            if scope.insert(sido.clone()) {
                todo.extend(
                    self.successors
                        .get(&format!("{sido}00000000"))
                        .into_iter()
                        .flatten()
                        .map(|new| head(new, 2).to_owned()),
                );
            }
        }
        scope
    }

    /// The days `old`'s own change is dated on: its 폐지일 and the day after.
    fn change_window(&self, old: &str) -> BTreeSet<String> {
        let day = self.abolished_date(old);
        match self.next_day.get(day.as_str()) {
            Some(next) if !day.is_empty() => BTreeSet::from([next.clone(), day]),
            _ => BTreeSet::new(),
        }
    }

    fn jibun_candidates(&mut self, old: &str, evidence: &'a JibunEvidence) -> Vec<String> {
        let window = self.change_window(old);
        if window.is_empty() {
            return Vec::new();
        }
        let (scope, level) = (self.sido_scope(old), code_level(old));
        self.newly_held(evidence)
            .into_iter()
            .filter(|new| {
                code_level(new) == level
                    && scope.contains(head(new, 2))
                    && self
                        .row(new)
                        .is_some_and(|row| window.contains(&row.created_date))
            })
            .collect()
    }

    /// How many of `old`'s parcels `new` holds as the same land.
    fn overlap(&self, old: &str, new: &str, evidence: &JibunEvidence) -> usize {
        let (relative, absolute) = self.inputs.land_tolerance;
        let Some(after) = evidence.after.get(new) else {
            return 0;
        };
        evidence
            .before
            .get(old)
            .into_iter()
            .flatten()
            .filter(|(lot, (jimok, area))| {
                after.get(*lot).is_some_and(|(jimok_after, area_after)| {
                    !jimok.is_empty()
                        && jimok == jimok_after
                        && (area - area_after).abs() <= (relative * area).max(absolute)
                })
            })
            .count()
    }

    /// (best new code, its share of the old code's parcels, whether it is the only best).
    #[allow(clippy::cast_precision_loss)] // parcel counts are far below 2^52
    fn jibun_best(&mut self, old: &str) -> (String, f64, bool) {
        let (Some(evidence), _) = self.evidence(old) else {
            return (String::new(), 0.0, false);
        };
        let before = evidence.before.get(old).map_or(0, BTreeMap::len);
        if before == 0 {
            return (String::new(), 0.0, false);
        }
        let mut scored: Vec<(usize, String)> = self
            .jibun_candidates(old, evidence)
            .into_iter()
            .map(|new| (self.overlap(old, &new, evidence), new))
            .collect();
        scored.sort_unstable_by(|left, right| right.cmp(left));
        match scored.as_slice() {
            [] | [(0, _), ..] => (String::new(), 0.0, false),
            [(best, new), rest @ ..] => {
                let unique = rest.first().is_none_or(|(next, _)| best > next);
                (new.clone(), *best as f64 / before as f64, unique)
            }
        }
    }

    /// (how many of `old`'s earlier parcels the official parcel rows link, how many it held).
    fn parcel_coverage(&self, old: &str) -> Option<(usize, usize)> {
        let (evidence, _) = self.evidence(old);
        let before = evidence
            .and_then(|evidence| evidence.before.get(old))
            .filter(|before| !before.is_empty())?;
        let linked = self.linked_lots.get(old).map_or(0, |lots| {
            lots.iter().filter(|lot| before.contains_key(*lot)).count()
        });
        Some((linked, before.len()))
    }

    /// (the one current code the parcel-number history moves `old` into, which rows said so).
    #[allow(clippy::cast_precision_loss)]
    fn official_answer(&self, old: &str) -> (String, &'static str) {
        let (targets, how, _) = self.event_moves(old);
        if let [target] = targets.iter().collect::<Vec<_>>()[..] {
            if self.alive.contains(target.as_str()) {
                return (target.clone(), how);
            }
        }
        if let Some(dong) = self
            .dong_links_by_old
            .get(old)
            .filter(|dong| !dong.is_empty())
        {
            return match dong.first() {
                Some(new) if dong.len() == 1 && self.alive.contains(new.as_str()) => {
                    (new.clone(), "dong_level")
                }
                _ => (String::new(), ""),
            };
        }
        let news: Vec<&String> = self
            .links_by_old
            .get(old)
            .into_iter()
            .flat_map(BTreeMap::keys)
            .collect();
        if let ([new], Some((linked, held))) = (&news[..], self.parcel_coverage(old)) {
            if self.alive.contains(new.as_str())
                && linked as f64 / held as f64 >= self.inputs.min_share
            {
                return ((*new).clone(), "parcel_level");
            }
        }
        (String::new(), "")
    }

    /// (the codes decisive official evidence of `old`'s own change moves it into, which rows said
    /// so, the lots of that move). Only rows dated in its change window count.
    fn event_moves(&self, old: &str) -> (BTreeSet<String>, &'static str, BTreeSet<String>) {
        let window = self.change_window(old);
        let rows: Vec<(&str, &str)> = self
            .dated_by_old
            .get(old)
            .into_iter()
            .flatten()
            .filter(|(_, _, day)| window.contains(day))
            .map(|(lot, new, _)| (lot.as_str(), new.as_str()))
            .collect();
        let (targets, how, lots) = self.decisive_moves(old, &rows);
        (targets.into_keys().collect(), how, lots)
    }

    /// Of official rows (old lot, or "" for a 동-level row; new code): ({each code they decisively
    /// move `old` into: its share, None for a 동-level row}, which rows said so, the lots moved).
    #[allow(clippy::cast_precision_loss)]
    fn decisive_moves(
        &self,
        old: &str,
        rows: &[(&str, &str)],
    ) -> (
        BTreeMap<String, Option<f64>>,
        &'static str,
        BTreeSet<String>,
    ) {
        let whole: BTreeMap<String, Option<f64>> = rows
            .iter()
            .filter(|(lot, _)| lot.is_empty())
            .map(|(_, new)| ((*new).to_owned(), None))
            .collect();
        if !whole.is_empty() {
            return (whole, "dong_level", BTreeSet::new());
        }
        let (evidence, _) = self.evidence(old);
        let before = evidence.and_then(|evidence| evidence.before.get(old));
        let held = before.map_or(0, BTreeMap::len);
        let mut moved: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (lot, new) in rows {
            if before.is_some_and(|before| before.contains_key(*lot)) {
                moved
                    .entry((*new).to_owned())
                    .or_default()
                    .insert((*lot).to_owned());
            }
        }
        let mut targets = BTreeMap::new();
        let mut lots = BTreeSet::new();
        for (new, moved_lots) in moved {
            let share = moved_lots.len() as f64 / held as f64;
            if share >= self.inputs.min_share {
                targets.insert(new, Some(share));
                lots.extend(moved_lots);
            }
        }
        (targets, "parcel_level", lots)
    }

    /// Decisive official evidence dated outside `old`'s change window that moves it somewhere its
    /// pair does not name.
    fn off_window_moves(&self, old: &str) -> Vec<OffWindowMove> {
        let window = self.change_window(old);
        let paired = self.successors.get(old).cloned().unwrap_or_default();
        let mut by_day: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for (lot, new, day) in self.dated_by_old.get(old).into_iter().flatten() {
            if !window.contains(day) {
                by_day
                    .entry(day.as_str())
                    .or_default()
                    .push((lot.as_str(), new.as_str()));
            }
        }
        let mut found = Vec::new();
        for (day, rows) in by_day {
            let (targets, how, _) = self.decisive_moves(old, &rows);
            found.extend(
                targets
                    .into_iter()
                    .filter(|(new, _)| !paired.contains(new))
                    .map(|(new, share)| OffWindowMove {
                        new,
                        changed_on: day.to_owned(),
                        kind: how.to_owned(),
                        share: share.map(round4),
                    }),
            );
        }
        found
    }

    /// The decisive official evidence of `old`'s own change when it moves `old` somewhere other
    /// than `new`; None when it names `new` or says nothing.
    fn official_contradiction(&self, old: &str, new: &str) -> Option<Against> {
        if !is_leaf(old) {
            return None;
        }
        let (targets, how, _) = self.event_moves(old);
        if targets.is_empty() || targets.contains(new) {
            return None;
        }
        Some(Against {
            official_targets: targets.into_iter().collect(),
            kind: how.to_owned(),
            changed_on: self.change_window(old).into_iter().collect(),
        })
    }

    /// Records once that this run's inference gave way to the official evidence.
    fn overrule(&mut self, old: &str, new: &str, source: &str, against: Against) {
        self.overruled
            .entry((old.to_owned(), new.to_owned(), source.to_owned()))
            .or_insert_with(|| Contradicted {
                old_code: old.to_owned(),
                new_code: new.to_owned(),
                source: source.to_owned(),
                effective_date: None,
                against,
            });
    }

    fn partial_moves(&self, old: &str) -> usize {
        let (_, _, decided) = self.event_moves(old);
        self.linked_lots
            .get(old)
            .map_or(0, |lots| lots.difference(&decided).count())
    }

    fn jibun_answer(&mut self, old: &str) -> (String, f64) {
        let (best, share, unique) = self.jibun_best(old);
        if !best.is_empty() && unique && share >= self.inputs.min_share {
            (best, share)
        } else {
            (String::new(), 0.0)
        }
    }

    fn jibun_source(&self, old: &str) -> String {
        format!(
            "derived:parcel-jibun:{}",
            self.evidence(old)
                .0
                .map(|evidence| evidence.label.as_str())
                .unwrap_or_default()
        )
    }

    /// Official parcel-number history first, then the 지번 step; the official answer wins.
    fn settle_leaf(&mut self, old: &str) {
        let (official, how) = self.official_answer(old);
        let (mut by_land, share) = self.jibun_answer(old);
        if !by_land.is_empty() {
            let source = self.jibun_source(old);
            let against = if official.is_empty() {
                self.official_contradiction(old, &by_land)
            } else if official == by_land {
                None
            } else {
                Some(Against {
                    official_targets: vec![official.clone()],
                    kind: how.to_owned(),
                    changed_on: Vec::new(),
                })
            };
            if let Some(against) = against {
                self.overrule(old, &by_land, &source, against);
                by_land.clear();
            }
        }
        if !official.is_empty() {
            self.accept(
                old,
                &official,
                "official:parcel-history",
                "official_parcel_history",
                how,
            );
        } else if !by_land.is_empty() {
            let source = self.jibun_source(old);
            self.accept(
                old,
                &by_land,
                &source,
                "jibun",
                &format!("jibun_share:{share:.4}"),
            );
        }
    }

    fn leaf_weight(&mut self, code: &str) -> usize {
        if let Some(weight) = self.weight.get(code) {
            return *weight;
        }
        let weight = self.evidence(code).0.map_or(1, |evidence| {
            evidence.before.get(code).map_or(0, BTreeMap::len).max(1)
        });
        self.weight.insert(code.to_owned(), weight);
        weight
    }

    /// Where a 시도's or 시군구's own 동·리 went: ({new code at its level: weight of the leaves
    /// paired into it}, total weight of its abolished leaves).
    fn children_received(&mut self, old: &str) -> (BTreeMap<String, usize>, usize) {
        let level = code_level(old);
        let leaves = self.leaves_under.get(old).cloned().unwrap_or_default();
        let mut received: BTreeMap<String, usize> = BTreeMap::new();
        let mut total = 0;
        for code in &leaves {
            let weight = self.leaf_weight(code);
            total += weight;
            for new in self.successors.get(code).cloned().unwrap_or_default() {
                *received.entry(parent_at(&new, level)).or_default() += weight;
            }
        }
        (received, total)
    }

    /// (시군구 before, 시군구 after) of every pair held.
    fn sigungu_moves(&self) -> BTreeSet<(String, String)> {
        self.successors
            .iter()
            .flat_map(|(old, news)| {
                news.iter()
                    .map(move |new| (head(old, 5).to_owned(), head(new, 5).to_owned()))
            })
            .collect()
    }

    /// The date + name rule between a 동 and a 리, for what nothing else settles: {old: new}.
    ///
    /// A 동 that becomes a 리 of a 읍, or a 리 that becomes a 동, keeps its name but for that last letter. The movement
    /// history says so too, but its file comes out weeks after the code table's day.
    fn renamed_across_levels(&self) -> BTreeMap<String, String> {
        let taken: BTreeSet<&String> = self.successors.values().flatten().collect();
        let mapping = self.sigungu_moves();
        let mut candidates = BTreeMap::new();
        for old in self.unsettled() {
            let Some(row) = self.row(&old).filter(|_| self.named(&old)) else {
                continue;
            };
            let name = own_name(row);
            let (level, name) = match (name.strip_suffix('동'), name.strip_suffix('리')) {
                (Some(stem), _) if code_level(&old) == "eupmyeondong" => {
                    ("ri", format!("{stem}리"))
                }
                (_, Some(stem)) if code_level(&old) == "ri" => {
                    ("eupmyeondong", format!("{stem}동"))
                }
                _ => continue,
            };
            let found: BTreeSet<String> = self
                .created
                .get(&(row.abolished_date.as_str(), level, name.as_str()))
                .into_iter()
                .flatten()
                .map(|new| (*new).to_owned())
                .filter(|new| {
                    let (before, after) = (head(&old, 5).to_owned(), head(new, 5).to_owned());
                    !taken.contains(new)
                        && (before == after || mapping.contains(&(before, after)))
                        // The table writes the 폐지일 for a 생성일 it does not know.
                        && self.abolished_date(new) != row.abolished_date
                        && !self.divided(&old, new)
                })
                .collect();
            candidates.insert(old, found);
        }
        one_to_one(&candidates)
    }

    /// Whether the official rows of `old`'s own change divide it: none moves it whole, and a lot's names a code that is
    /// not `new`.
    fn divided(&self, old: &str, new: &str) -> bool {
        let window = self.change_window(old);
        let rows: Vec<&(String, String, String)> = self
            .dated_by_old
            .get(old)
            .into_iter()
            .flatten()
            .filter(|(_, _, day)| window.contains(day))
            .collect();
        rows.iter().all(|(lot, _, _)| !lot.is_empty())
            && rows.iter().any(|(_, target, _)| target != new)
    }

    /// Accepts what the date + name rule answers, unless official evidence names another code.
    fn accept_named(&mut self, old: &str, new: &str, detail: &str) {
        let source = format!("derived:code-go-kr:date+name:{}", self.abolished_date(old));
        match self.official_contradiction(old, new) {
            Some(against) => self.overrule(old, new, &source, against),
            None => self.accept(old, new, &source, "rule", detail),
        }
    }

    /// The date + name rule for the codes of `level` no official or code-table pair holds:
    /// {old: (new, detail)}, in its two fixed steps.
    fn date_name_answers(&self, level: &str) -> BTreeMap<String, (String, &'static str)> {
        let pending: Vec<&String> = self
            .olds
            .iter()
            .filter(|old| {
                code_level(old) == level
                    && !self.lineage_held.contains(*old)
                    && !self.answered_by_name.contains(*old)
                    && self.named(old)
            })
            .collect();
        // Step 1: the unique matches, under the parent first.
        let mut answers: BTreeMap<String, (String, &'static str)> = BTreeMap::new();
        for old in &pending {
            let found = self.name_candidates(old, false);
            if let (1, Some(new)) = (found.len(), found.first()) {
                answers.insert((*old).clone(), (new.clone(), ""));
            }
        }
        if !matches!(level, "sigungu" | "eupmyeondong") {
            return answers;
        }
        let taken: BTreeSet<String> = answers.values().map(|(new, _)| new.clone()).collect();
        let in_sido: BTreeMap<String, BTreeSet<String>> = pending
            .iter()
            .filter(|old| !answers.contains_key(**old))
            .filter_map(|old| {
                let found: BTreeSet<String> = self
                    .name_candidates(old, true)
                    .difference(&taken)
                    .cloned()
                    .collect();
                (!found.is_empty()).then(|| ((*old).clone(), found))
            })
            .collect();
        answers.extend(
            one_to_one(&in_sido)
                .into_iter()
                .map(|(old, new)| (old, (new, "sido"))),
        );
        // Step 2: inside the 시군구 mapping the pairs and step 1 give.
        let mut mapping = self.sigungu_moves();
        mapping.extend(
            answers
                .iter()
                .map(|(old, (new, _))| (head(old, 5).to_owned(), head(new, 5).to_owned())),
        );
        let taken: BTreeSet<String> = answers.values().map(|(new, _)| new.clone()).collect();
        let inside: BTreeMap<String, BTreeSet<String>> = in_sido
            .iter()
            .filter(|(old, _)| !answers.contains_key(*old))
            .map(|(old, news)| {
                let kept = news
                    .iter()
                    .filter(|new| {
                        mapping.contains(&(head(old, 5).to_owned(), head(new, 5).to_owned()))
                            && !taken.contains(*new)
                    })
                    .cloned()
                    .collect();
                (old.clone(), kept)
            })
            .collect();
        answers.extend(
            one_to_one(&inside)
                .into_iter()
                .map(|(old, new)| (old, (new, "sigungu_mapping"))),
        );
        answers
    }

    /// The olds no pair settles yet, ordered top-down (level, then code).
    fn unsettled(&self) -> Vec<String> {
        let mut unsettled: Vec<String> = self
            .olds
            .iter()
            .filter(|old| !self.successors.contains_key(*old))
            .cloned()
            .collect();
        unsettled
            .sort_by(|left, right| (level_index(left), left).cmp(&(level_index(right), right)));
        unsettled
    }

    fn settle_recorded(&mut self, old: &str) {
        let Some(recorded) = self.decided_by_old.remove(old) else {
            return;
        };
        let mut standing = Vec::new();
        for pair in recorded {
            let source = pair.source.as_str();
            let against = if source.starts_with("official:") {
                None
            } else {
                self.official_contradiction(old, &pair.new_code)
            };
            if let Some(against) = against {
                if DERIVED_SOURCES
                    .iter()
                    .any(|prefix| source.starts_with(prefix))
                {
                    // Withdrawn: the code is settled below as if the pair had never been recorded.
                    self.result.superseded.push(Contradicted {
                        old_code: old.to_owned(),
                        new_code: pair.new_code.clone(),
                        source: source.to_owned(),
                        effective_date: Some(self.abolished_date(old)),
                        against,
                    });
                    continue;
                }
                if source.starts_with(STEWARD_SOURCE) {
                    self.result.steward_contradicted.insert(
                        old.to_owned(),
                        StewardContradiction {
                            steward_pair: pair.new_code.clone(),
                            steward_source: source.to_owned(),
                            against,
                        },
                    );
                }
            }
            standing.push(pair);
        }
        if standing.is_empty() {
            return;
        }
        self.decided_by_old.insert(old.to_owned(), standing.clone());
        for pair in standing {
            let verdict = pair
                .rule_verdict
                .as_deref()
                .filter(|verdict| !verdict.is_empty())
                .unwrap_or("steward");
            let detail = pair.detail.as_deref().unwrap_or_default();
            self.accept(old, &pair.new_code, &pair.source, verdict, detail);
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn run(&mut self) {
        loop {
            let before_round = self.result.pairs.len();
            for old in self.unsettled() {
                // 0: what the change table records
                if self.decided_by_old.contains_key(&old) {
                    self.settle_recorded(&old);
                }
            }
            for level in LEVELS {
                // 1: date + name, top-down
                for (old, (new, detail)) in self.date_name_answers(level) {
                    self.answered_by_name.insert(old.clone());
                    if self
                        .successors
                        .get(&old)
                        .is_some_and(|held| !held.is_empty() && !held.contains(&new))
                    {
                        // Another source names another code: the rule adds no second successor.
                        continue;
                    }
                    self.accept_named(&old, &new, detail);
                }
            }
            for old in self.unsettled().into_iter().rev() {
                if is_leaf(&old) {
                    self.settle_leaf(&old); // 2 and 3
                    continue;
                }
                let (received, total) = self.children_received(&old); // 4
                let best = received
                    .into_iter()
                    .max_by(|left, right| (left.1, &left.0).cmp(&(right.1, &right.0)));
                if let (true, Some((parent, got))) = (total > 0, best) {
                    let share = got as f64 / total as f64;
                    if parent != old
                        && self.alive.contains(parent.as_str())
                        && share >= self.inputs.min_share
                    {
                        self.accept(
                            &old,
                            &parent,
                            "derived:children",
                            "rollup",
                            &format!("children_share:{share:.4}"),
                        );
                    }
                }
            }
            for (old, new) in self.renamed_across_levels() {
                self.accept_named(&old, &new, "across_levels"); // 5
            }
            if self.result.pairs.len() == before_round {
                break;
            }
        }
    }

    #[allow(clippy::cast_precision_loss, clippy::too_many_lines)] // one review item, as the Python builds it
    fn review_item(&mut self, old: &str) -> ReviewItem {
        let row = self.row(old);
        let candidates = self.narrowest_candidates(old);
        let (best, share, unique) = self.jibun_best(old);
        let (evidence, waiting_for) = self.evidence(old);
        let before = evidence
            .and_then(|evidence| evidence.before.get(old))
            .map_or(0, BTreeMap::len);
        let mut split_into: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(evidence) = evidence {
            for new in self.jibun_candidates(old, evidence) {
                let held = self.overlap(old, &new, evidence);
                if held > 0 {
                    split_into.insert(new, held);
                }
            }
        }
        let mut missing = String::new();
        let (mut seen, mut status) = if evidence.is_none() {
            strip_below_wait(&waiting_for).clone_into(&mut missing);
            (waiting_for, "awaiting_data")
        } else if before == 0 {
            ("no parcels before".to_owned(), "steward")
        } else if best.is_empty() {
            // Every 지번 left (renumbered), or none is the same land: only the parcel-number
            // history can say where.
            let off = self.inputs.official_links.is_none();
            if off {
                OFFICIAL_HISTORY_MISSING.clone_into(&mut missing);
            }
            (
                "no 지번 in any new code".to_owned(),
                if off { "awaiting_data" } else { "steward" },
            )
        } else {
            let seen = format!(
                "best {best} share {share:.4}{}",
                if unique { "" } else { " (tied)" }
            );
            let line = (1.0 - self.inputs.min_share) * before as f64;
            let real = split_into
                .values()
                .filter(|held| **held as f64 >= line)
                .count();
            (
                seen,
                if real > 1 && unique {
                    "split"
                } else {
                    "steward"
                },
            )
        };
        let children = if is_leaf(old) {
            BTreeMap::new()
        } else {
            self.children_received(old).0
        };
        if children.len() > 1 {
            seen = format!("{seen}; its 동·리 went to {} codes", children.len());
            (status, split_into) = ("split", children);
            missing.clear();
        }
        let dong_split = self.dong_links_by_old.get(old).cloned().unwrap_or_default();
        let official_split: BTreeMap<String, usize> = if dong_split.is_empty() {
            self.links_by_old.get(old).cloned().unwrap_or_default()
        } else {
            dong_split.iter().map(|new| (new.clone(), 1)).collect()
        };
        if official_split.len() > 1 && status != "split" {
            seen = format!("{seen}; official history splits it");
            (status, split_into) = ("split", official_split);
            missing.clear();
        } else if !official_split.is_empty() && status != "split" && dong_split.is_empty() {
            let partial = match self.parcel_coverage(old) {
                Some((linked, held)) => {
                    format!("official partial: {linked} of {held} parcels linked")
                }
                None => "official partial: no edition says how many parcels it held".to_owned(),
            };
            seen = format!("{seen}; {partial}");
            status = "awaiting_data";
            missing = partial;
        }
        let mut listed: BTreeSet<String> = candidates.iter().cloned().collect();
        if !best.is_empty() {
            listed.insert(best);
        }
        ReviewItem::Pair {
            kind: "pair".to_owned(),
            old_code: old.to_owned(),
            level: code_level(old).to_owned(),
            status: status.to_owned(),
            reason: if candidates.is_empty() {
                "no_candidate"
            } else {
                "ambiguous_name_match"
            }
            .to_owned(),
            candidates: listed.into_iter().collect(),
            jibun: seen,
            split_into,
            waiting_for: missing,
            as_of: row
                .map(|row| row.abolished_date.clone())
                .unwrap_or_default(),
            name: row.map(|row| row.full_name.clone()).unwrap_or_default(),
        }
    }

    fn finish(mut self) -> PairingResult {
        for old in self.unsettled() {
            let item = self.review_item(&old);
            self.result.review.push(item);
        }
        let mut ordered: Vec<String> = self.olds.iter().cloned().collect();
        ordered.sort_by(|left, right| (level_index(left), left).cmp(&(level_index(right), right)));
        for old in &ordered {
            let moves = self.partial_moves(old);
            if moves > 0 {
                self.result
                    .official_partial_moves
                    .insert(old.clone(), moves);
            }
        }
        for old in &ordered {
            let found = if is_leaf(old) {
                self.off_window_moves(old)
            } else {
                Vec::new()
            };
            if found.is_empty() {
                continue;
            }
            let row = self.row(old);
            self.result.review.push(ReviewItem::OfficialOffWindow {
                kind: "official_off_window".to_owned(),
                old_code: old.clone(),
                level: code_level(old).to_owned(),
                status: "official_disagrees_off_window".to_owned(),
                paired_with: self
                    .successors
                    .get(old)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect(),
                official: found.clone(),
                as_of: row
                    .map(|row| row.abolished_date.clone())
                    .unwrap_or_default(),
                name: row.map(|row| row.full_name.clone()).unwrap_or_default(),
            });
            self.result
                .official_off_window_decisive
                .insert(old.clone(), found);
        }
        self.result.overruled = std::mem::take(&mut self.overruled).into_values().collect();
        for (old, contradiction) in &self.result.steward_contradicted {
            let row = self.row(old);
            self.result
                .review
                .push(ReviewItem::OfficialContradictsSteward {
                    kind: "official_contradicts_steward".to_owned(),
                    old_code: old.clone(),
                    level: code_level(old).to_owned(),
                    status: "official_contradicts_steward".to_owned(),
                    steward_pair: contradiction.steward_pair.clone(),
                    steward_source: contradiction.steward_source.clone(),
                    official: contradiction.against.clone(),
                    as_of: row
                        .map(|row| row.abolished_date.clone())
                        .unwrap_or_default(),
                    name: row.map(|row| row.full_name.clone()).unwrap_or_default(),
                });
        }
        self.result
    }
}

/// `waiting_for` without the "N codes below wait: " a 시군구 or 시도 rolling up from waiting 동 gets.
fn strip_below_wait(waiting_for: &str) -> &str {
    let digits = waiting_for.bytes().take_while(u8::is_ascii_digit).count();
    match tail(waiting_for, digits).strip_prefix(" codes below wait: ") {
        Some(rest) if digits > 0 => rest,
        _ => waiting_for,
    }
}
