//! The review queue as a run hands it to the steward database.
//!
//! A handoff is one whole list: the parcels the lineage left open, the rows of one source no lot was
//! found for, or the 법정동 codes no rule paired (the pairing run writes that one as a file). The
//! database is a projection: a load replaces the list's items, so one that is partial, reordered in
//! time, or inconsistent must be refused here.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    evidence_etag, Candidate, ItemKind, LegalDongCandidate, LegalDongEvidence,
    PlaceReferenceEvidence, ReviewStatus, StewardshipError,
};

/// The only schema this loader reads.
pub const HANDOFF_SCHEMA_VERSION: &str = "foundation-platform.lineage_review_handoff.v1";

/// One item of the queue as handed off.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffItem {
    /// Stable item id.
    pub item_id: Uuid,
    /// The parcel.
    pub subject_code: String,
    /// Why it is on the queue.
    pub status: ReviewStatus,
    /// Candidates exactly as the queue wrote them.
    pub candidates_json: String,
    /// The fingerprint the queue computed.
    pub evidence_etag: String,
    /// Earlier cadastral snapshot of the latest lineage row.
    pub from_snapshot_id: Option<String>,
    /// Later cadastral snapshot of the latest lineage row.
    pub to_snapshot_id: Option<String>,
    /// 법정동 items only: the evidence the pairing run recorded, a JSON object.
    #[serde(default)]
    pub evidence_json: Option<String>,
}

/// One whole list: what a run computed and the steward database loads (one type for both ends).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewHandoff {
    /// Must be [`HANDOFF_SCHEMA_VERSION`].
    pub schema_version: String,
    /// `parcel`, `legal_dong` or `place_reference`.
    pub unit: String,
    /// The source table a `place_reference` list is of; absent for the other units. A load replaces that
    /// source's items alone, so a source no run read keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// When the queue job published it.
    pub published_at_utc: DateTime<Utc>,
    /// How many items the writer wrote.
    pub item_count: usize,
    /// The items.
    pub items: Vec<HandoffItem>,
}

impl ReviewHandoff {
    /// The whole list `items` makes, held to the checks a file is held to.
    ///
    /// # Errors
    /// Returns [`StewardshipError::InvalidInput`] naming the first thing wrong with it.
    pub fn of(
        unit: ItemKind,
        source: Option<&str>,
        published_at_utc: DateTime<Utc>,
        items: Vec<HandoffItem>,
    ) -> Result<Self, StewardshipError> {
        Self {
            schema_version: HANDOFF_SCHEMA_VERSION.to_owned(),
            unit: unit.wire().to_owned(),
            source: source.map(str::to_owned),
            published_at_utc,
            item_count: items.len(),
            items,
        }
        .checked()
    }

    fn checked(self) -> Result<Self, StewardshipError> {
        let invalid = |message: String| StewardshipError::InvalidInput(message);
        if self.schema_version != HANDOFF_SCHEMA_VERSION {
            return Err(invalid(format!(
                "unknown handoff schema {}",
                self.schema_version
            )));
        }
        let kind = ItemKind::from_wire(&self.unit)
            .map_err(|_| invalid(format!("unknown unit {}", self.unit)))?;
        if self.source.is_some() != (kind == ItemKind::PlaceReference) {
            return Err(invalid(
                "a place_reference list names its source table, and no other list does".to_owned(),
            ));
        }
        if self.item_count != self.items.len() {
            return Err(invalid(format!(
                "handoff says {} items but holds {}",
                self.item_count,
                self.items.len()
            )));
        }
        let mut ids = HashSet::new();
        let mut subjects = HashSet::new();
        for item in &self.items {
            let code = &item.subject_code;
            if !kind.is_code(code) {
                return Err(invalid(format!("{code} is not a {} code", kind.wire())));
            }
            if !kind.has_status(item.status) {
                return Err(invalid(format!(
                    "{code}: {} is not a {} status",
                    item.status,
                    kind.wire()
                )));
            }
            if !ids.insert(item.item_id) || !subjects.insert(code.as_str()) {
                return Err(invalid(format!("{code} appears twice")));
            }
            match kind {
                ItemKind::Parcel => {
                    serde_json::from_str::<Vec<Candidate>>(&item.candidates_json).map_err(
                        |error| invalid(format!("{code}: candidates do not parse: {error}")),
                    )?;
                }
                ItemKind::LegalDong => {
                    let offered =
                        serde_json::from_str::<Vec<LegalDongCandidate>>(&item.candidates_json)
                            .map_err(|error| {
                                invalid(format!("{code}: candidates do not parse: {error}"))
                            })?;
                    if let Some(bad) = offered
                        .iter()
                        .find(|c| !kind.is_code(&c.code) || c.code == *code)
                    {
                        return Err(invalid(format!(
                            "{code}: {} is not a candidate code",
                            bad.code
                        )));
                    }
                }
                ItemKind::PlaceReference => {
                    let evidence =
                        serde_json::from_str::<PlaceReferenceEvidence>(&item.candidates_json)
                            .map_err(|error| {
                                invalid(format!("{code}: evidence does not parse: {error}"))
                            })?;
                    if evidence.subject_code() != *code
                        || self.source.as_ref() != Some(&evidence.source)
                    {
                        return Err(invalid(format!(
                            "{code}: its evidence names {}",
                            evidence.subject_code()
                        )));
                    }
                }
            }
            let evidence = item
                .evidence_json
                .as_deref()
                .map(|text| serde_json::from_str::<LegalDongEvidence>(text).is_ok());
            if evidence != (kind == ItemKind::LegalDong).then_some(true) {
                return Err(invalid(format!(
                    "{code}: evidence_json is the pairing run's evidence on legal_dong items and absent otherwise"
                )));
            }
            if item.evidence_etag != evidence_etag(item.status, &item.candidates_json) {
                return Err(invalid(format!(
                    "{code}: evidence_etag does not match its candidates"
                )));
            }
        }
        Ok(self)
    }
}

/// Parses and checks a handoff file.
///
/// # Errors
/// Returns [`StewardshipError::InvalidInput`] naming the first thing wrong with it.
pub fn parse_handoff(text: &str) -> Result<ReviewHandoff, StewardshipError> {
    serde_json::from_str::<ReviewHandoff>(text)
        .map_err(|error| {
            StewardshipError::InvalidInput(format!("handoff does not parse: {error}"))
        })?
        .checked()
}
