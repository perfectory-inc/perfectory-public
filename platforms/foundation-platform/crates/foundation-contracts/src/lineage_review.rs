//! Wire contract of the steward API.
//!
//! Items are parcel lineage or, as a second kind, the pairs of abolished 법정동 codes.
//!
//! The staff console (Dawneer) uses these types by path, so a change here breaks its
//! build in the same CI run instead of in production.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Why an item is on the review queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageReviewStatus {
    /// Area and category match uniquely but ownership differs.
    NeedsReview,
    /// Nothing matched.
    Pending,
    /// An automatic link sampled for quality review.
    Sample,
    /// A 법정동 change the data did not pair; a steward may pair it.
    Steward,
    /// A 법정동 split into several codes; the data records it, a steward cannot approve it.
    Split,
    /// A 법정동 change waiting for the data that decides it; a steward cannot approve it.
    AwaitingData,
}

/// What a review item decides.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageReviewKind {
    /// Where a parcel came from: the subject is the newer PNU, a candidate an older PNU.
    Parcel,
    /// Where an abolished 법정동 code went: the subject is the old code, a candidate a new code.
    LegalDong,
    /// Rows a parcel source could not place: the subject is
    /// `<source table>|<reason>|<법정동 code or ->`. Read, not linked: a resolver rule or the
    /// source's value settles it.
    PlaceReference,
}

/// What the place-reference queue recorded for one (source, reason, 법정동 code).
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineagePlaceReferenceEvidence {
    /// The Silver table, `silver.<name>`.
    pub source: String,
    /// The rows' `pnu_unresolved_reason`.
    pub reason: String,
    /// The rows' 10-digit 법정동 code, when the source has one.
    pub legal_dong_code: Option<String>,
    /// How many current rows stand behind the item.
    pub rows: u64,
    /// A few of those rows' keys, for a steward to look up.
    pub sample_row_keys: Vec<String>,
}

/// One new code the pairing run offers for an abolished 법정동 code.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageLegalDongCandidate {
    /// The new 10-digit code.
    pub code: String,
    /// Its full name in the code table.
    pub name: String,
    /// The day the code table says it was created, `YYYYMMDD` or empty.
    pub created_date: String,
}

/// What the pairing run recorded about an abolished 법정동 code.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageLegalDongEvidence {
    /// The old code's full name in the code table.
    pub name: String,
    /// `sido`, `sigungu`, `eupmyeondong` or `ri`.
    pub level: String,
    /// The day the code table says it was abolished, `YYYYMMDD` or empty.
    pub abolished_date: String,
    /// Why the date + name rule did not pair it: `ambiguous_name_match` or `no_candidate`.
    pub rule: String,
    /// What the 지번 step saw.
    pub jibun: String,
    /// Where its 지번 went when it split: new code → how many.
    pub split_into: BTreeMap<String, u64>,
    /// The evidence it waits for, when awaiting data.
    pub waiting_for: String,
    /// Whether the run read the official parcel-number history (`VWorld` 30527): `read` or
    /// `not_collected`.
    pub official_history: String,
    /// How many of its parcels the official rows move without deciding the pair.
    pub official_partial_moves: u64,
    /// The new codes offered; empty when the run found none (any other code may then be named).
    pub candidates: Vec<LineageLegalDongCandidate>,
}

/// What a steward decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageDecisionOutcome {
    /// The parcel is the same land as the named candidate.
    Link,
    /// None of the candidates is the same land.
    NotALink,
    /// This steward cannot tell; another steward takes it.
    Unsure,
    /// Hand the item to an adjudicator.
    Escalate,
}

/// The fixed reasons a lineage-writing decision cites.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageReasonCode {
    /// The building register ties the two numbers.
    BuildingRegister,
    /// Ownership records tie the two numbers.
    OwnershipRecord,
    /// Someone looked on site.
    SiteSurvey,
    /// A government document states it.
    OfficialDocument,
    /// The cadastral map shows it.
    CadastralMap,
    /// Anything else; the note says what.
    Other,
}

/// One candidate predecessor the derivation found.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageReviewCandidate {
    /// The older PNU.
    pub predecessor_pnu: String,
    /// Lineage relation.
    pub relation: String,
    /// Lineage grade.
    pub grade: String,
    /// What the evidence was.
    pub evidence_kind: String,
    /// Where the evidence is.
    pub evidence_ref: String,
    /// Whether this candidate is the link currently in effect.
    pub in_effect: bool,
}

/// Who holds an item.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageReviewClaim {
    /// The steward, by the number they sign in as.
    pub claimed_by: String,
    /// When the claim lapses.
    pub expires_at: DateTime<Utc>,
}

/// A stored decision.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageStewardDecision {
    /// Decision id.
    pub decision_id: String,
    /// What was decided.
    pub outcome: LineageDecisionOutcome,
    /// The linked candidate, for a link: an older PNU, or a new 법정동 code.
    pub candidate_code: Option<String>,
    /// Why, as a code.
    pub reason_code: Option<LineageReasonCode>,
    /// Why, in words.
    pub note: String,
    /// The steward, by the number they sign in as.
    pub decided_by: String,
    /// When.
    pub decided_at: DateTime<Utc>,
    /// Whether a second person must approve before it takes effect.
    pub requires_approval: bool,
    /// `approved` or `rejected`, once a second person has ruled.
    pub approval: Option<String>,
    /// Why the second person ruled so, in words.
    pub approval_note: Option<String>,
    /// The second person, by the number they sign in as.
    pub approved_by: Option<String>,
    /// When they ruled.
    pub approved_at: Option<DateTime<Utc>>,
    /// Whether this is the item's decision now: none after it is in effect, and its evidence has not changed.
    pub in_effect: bool,
}

/// A review item with its claim and decisions.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageReviewItem {
    /// Stable item id.
    pub item_id: String,
    /// What the item decides.
    pub kind: LineageReviewKind,
    /// The parcel (19-digit PNU), the abolished 법정동 code (10 digits), or the place reference
    /// (`<source table>|<reason>|<법정동 code or ->`).
    pub subject_code: String,
    /// Why it is on the queue.
    pub status: LineageReviewStatus,
    /// Send this back with a decision; a changed value means the evidence changed.
    pub evidence_etag: String,
    /// Parcel items: candidate predecessors with their evidence; empty on 법정동 items.
    pub candidates: Vec<LineageReviewCandidate>,
    /// 법정동 items: what the pairing run recorded, with the codes it offers.
    pub legal_dong: Option<LineageLegalDongEvidence>,
    /// Place-reference items: the source, reason, 법정동 code and row count behind it.
    #[serde(default)]
    pub place_reference: Option<LineagePlaceReferenceEvidence>,
    /// The live claim, if any.
    pub claim: Option<LineageReviewClaim>,
    /// Every decision, newest first.
    pub decisions: Vec<LineageStewardDecision>,
}

/// A review item as the list shows it: how much there is to look at. The item itself is read one at a time.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageReviewRow {
    /// Stable item id.
    pub item_id: String,
    /// What the item decides.
    pub kind: LineageReviewKind,
    /// As in [`LineageReviewItem::subject_code`].
    pub subject_code: String,
    /// Why it is on the queue.
    pub status: LineageReviewStatus,
    /// 법정동 items: the old code's full name.
    pub name: Option<String>,
    /// How many candidates it offers.
    pub candidates: usize,
    /// Place-reference items: how many current rows stand behind it.
    pub rows: Option<u64>,
    /// Whether a steward holds it now.
    pub claimed: bool,
    /// How many decisions were made on it.
    pub decisions: usize,
}

/// A page of review items.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageReviewItemPage {
    /// Items in subject-code order.
    pub items: Vec<LineageReviewRow>,
    /// Pass as `after` for the next page; absent on the last page.
    pub next_after: Option<String>,
}

/// A steward's decision on an item.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LineageDecisionRequest {
    /// What was decided.
    pub outcome: LineageDecisionOutcome,
    /// The chosen candidate; only for `link`.
    pub candidate_code: Option<String>,
    /// Optional for every kind and outcome.
    pub reason_code: Option<LineageReasonCode>,
    /// Free text; optional, required only when the reason is `other`.
    #[serde(default)]
    pub note: String,
    /// The `evidence_etag` of the item as read.
    pub evidence_etag: String,
}

/// What a decision call did.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageDecisionDisposition {
    /// Stored now.
    Recorded,
    /// The same Idempotency-Key and body came before; this is that result.
    Replayed,
    /// A dry run passed every check; nothing was stored.
    DryRunPassed,
}

/// The result of a decision call.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct LineageDecisionResponse {
    /// What the call did.
    pub disposition: LineageDecisionDisposition,
    /// Whether a second person must approve.
    pub requires_approval: bool,
    /// The stored decision; absent for a dry run.
    pub decision: Option<LineageStewardDecision>,
}

/// A second person's verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageApprovalVerdict {
    /// The decision takes effect.
    Approved,
    /// The decision does not take effect.
    Rejected,
}

/// A second person's ruling on a decision that needs one.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LineageApprovalRequest {
    /// The ruling.
    pub verdict: LineageApprovalVerdict,
    /// Why, in words; a rejection needs it.
    #[serde(default)]
    pub note: String,
}

/// A list of what waits for staff.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct StaffWaitingQueue {
    /// The list.
    pub queue: String,
    /// How many wait.
    pub waiting: i64,
    /// Since when the oldest does; absent when none does.
    pub since: Option<DateTime<Utc>>,
}

/// What waits for staff in the lists the asker may open.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct StaffWaiting {
    /// The lists, each with its count, none left out for being empty.
    pub queues: Vec<StaffWaitingQueue>,
}
