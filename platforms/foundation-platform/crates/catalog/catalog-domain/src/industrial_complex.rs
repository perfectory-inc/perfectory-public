//! Industrial complex wire classification.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical industrial complex classification.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum IndustrialComplexKind {
    /// National industrial complex.
    National,
    /// General industrial complex.
    General,
    /// Agricultural industrial complex.
    Agricultural,
    /// Urban high-tech industrial complex.
    UrbanHighTech,
}

impl IndustrialComplexKind {
    /// Every kind. The published contract lists its wire values from here.
    pub const ALL: [Self; 4] = [
        Self::National,
        Self::General,
        Self::Agricultural,
        Self::UrbanHighTech,
    ];

    /// Returns the stable wire value used by DB rows and HTTP DTOs.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::National => "national",
            Self::General => "general",
            Self::Agricultural => "agricultural",
            Self::UrbanHighTech => "urban_high_tech",
        }
    }

    /// Parses a stable wire value into a domain kind.
    ///
    /// # Errors
    /// Returns `ParseIndustrialComplexKindError::Unknown` for unsupported wire values.
    pub fn from_wire(raw: &str) -> Result<Self, ParseIndustrialComplexKindError> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.wire_name() == raw)
            .ok_or_else(|| ParseIndustrialComplexKindError::Unknown(raw.to_owned()))
    }
}

/// Error returned while parsing an industrial complex kind.
#[derive(Debug, Error)]
pub enum ParseIndustrialComplexKindError {
    /// Unsupported wire value.
    #[error("unknown IndustrialComplexKind wire value: {0:?}")]
    Unknown(String),
}

/// Where an industrial complex is in its development lifecycle.
///
/// The wire values are the ones `silver.industrial_complex` already admits. That table's exported
/// contract carries the same six strings, and the `industrial_complex_bronze_raw_rows` test pins
/// that list to this enum, the way it already pins the classification. Two spellings of one domain
/// is how the two drift apart, so the domain has exactly one owner — this enum — and the exported
/// list is checked against it rather than maintained beside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum IndustrialComplexStatus {
    /// Designated or under compensation; no site formation has started.
    Planned,
    /// Site formation is under way.
    Developing,
    /// Site formation is complete and the complex is in service.
    Operating,
    /// The designation changed and the current shape is not yet settled.
    Changed,
    /// The designation was withdrawn.
    Abolished,
    /// The source stated a lifecycle label this domain does not recognize.
    ///
    /// Distinct from `None`: `None` means the source said nothing, `Unknown` means it said
    /// something unreadable. Collapsing the two would delete the difference.
    Unknown,
}

impl IndustrialComplexStatus {
    /// Every status. The published contract lists its wire values from here.
    pub const ALL: [Self; 6] = [
        Self::Planned,
        Self::Developing,
        Self::Operating,
        Self::Changed,
        Self::Abolished,
        Self::Unknown,
    ];

    /// Returns the stable wire value used by DB rows and HTTP DTOs.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Developing => "developing",
            Self::Operating => "operating",
            Self::Changed => "changed",
            Self::Abolished => "abolished",
            Self::Unknown => "unknown",
        }
    }

    /// Parses a stable wire value into a domain status.
    ///
    /// # Errors
    /// Returns `ParseIndustrialComplexStatusError::Unknown` for unsupported wire values.
    pub fn from_wire(raw: &str) -> Result<Self, ParseIndustrialComplexStatusError> {
        Self::ALL
            .into_iter()
            .find(|status| status.wire_name() == raw)
            .ok_or_else(|| ParseIndustrialComplexStatusError::Unknown(raw.to_owned()))
    }
}

/// Error returned while parsing an industrial complex status.
#[derive(Debug, Error)]
pub enum ParseIndustrialComplexStatusError {
    /// Unsupported wire value.
    #[error("unknown IndustrialComplexStatus wire value: {0:?}")]
    Unknown(String),
}

/// How far the complex has got in selling or leasing its developed lots.
///
/// Distinct from [`IndustrialComplexStatus`], which is about building the complex: a complex can be
/// `Operating` and still have lots for sale. The source states both in separate columns
/// (`make_sttus_nm` and `lttot_sttus_nm`) and so does this domain.
///
/// Unlike [`IndustrialComplexStatus`] there is no `Unknown` member. That one exists because the
/// canonical table already held rows whose lifecycle label nothing had read; this domain starts
/// from a measured source whose whole 1,442-row table carries exactly the three labels below, and a
/// fourth would be a fact about the source worth failing over rather than a bucket to hide in.
/// Absence stays `None`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum IndustrialComplexLotSalesStatus {
    /// Lots are not on sale yet (`분양계획`).
    Planned,
    /// Lots are on sale (`분양중`).
    InProgress,
    /// Every lot has been sold or leased (`분양완료`).
    Completed,
}

impl IndustrialComplexLotSalesStatus {
    /// Every lot-sales status. The published contract lists its wire values from here.
    pub const ALL: [Self; 3] = [Self::Planned, Self::InProgress, Self::Completed];

    /// Returns the stable wire value used by DB rows, lakehouse columns, and HTTP DTOs.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }

    /// Parses a stable wire value into a domain lot-sales status.
    ///
    /// # Errors
    /// Returns `ParseIndustrialComplexLotSalesStatusError::Unknown` for unsupported wire values.
    pub fn from_wire(raw: &str) -> Result<Self, ParseIndustrialComplexLotSalesStatusError> {
        Self::ALL
            .into_iter()
            .find(|status| status.wire_name() == raw)
            .ok_or_else(|| ParseIndustrialComplexLotSalesStatusError::Unknown(raw.to_owned()))
    }
}

/// Error returned while parsing an industrial complex lot-sales status.
#[derive(Debug, Error)]
pub enum ParseIndustrialComplexLotSalesStatusError {
    /// Unsupported wire value.
    #[error("unknown IndustrialComplexLotSalesStatus wire value: {0:?}")]
    Unknown(String),
}

/// How far the complex's site formation has got, one value per word the source states.
///
/// Replaces [`IndustrialComplexStatus`], which merged `준비중` and `보상중` into one value and named
/// `조성완료` "operating", a fact the source does not state. Each value is named
/// after its source word, and only words a measured snapshot produced exist here: a new word is a
/// fact about the source to fail over, not a bucket to hide in.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum IndustrialComplexDevelopmentStage {
    /// Site formation is finished (`조성완료`).
    SiteCompleted,
    /// Site formation is under way (`조성중`).
    SiteInProgress,
    /// Being prepared; no site works yet (`준비중`).
    Preparing,
    /// Land compensation is being paid; no site works yet (`보상중`).
    Compensating,
}

impl IndustrialComplexDevelopmentStage {
    /// Every stage, in source order.
    pub const ALL: [Self; 4] = [
        Self::SiteCompleted,
        Self::SiteInProgress,
        Self::Preparing,
        Self::Compensating,
    ];

    /// Returns the stable wire value used by DB rows, lakehouse columns, and HTTP DTOs.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::SiteCompleted => "site_completed",
            Self::SiteInProgress => "site_in_progress",
            Self::Preparing => "preparing",
            Self::Compensating => "compensating",
        }
    }

    /// Parses a stable wire value into a development stage.
    ///
    /// # Errors
    /// Returns `ParseIndustrialComplexDevelopmentStageError::Unknown` for unsupported wire values.
    pub fn from_wire(raw: &str) -> Result<Self, ParseIndustrialComplexDevelopmentStageError> {
        Self::ALL
            .into_iter()
            .find(|stage| stage.wire_name() == raw)
            .ok_or_else(|| ParseIndustrialComplexDevelopmentStageError::Unknown(raw.to_owned()))
    }
}

/// Error returned while parsing an industrial complex development stage.
#[derive(Debug, Error)]
pub enum ParseIndustrialComplexDevelopmentStageError {
    /// Unsupported wire value.
    #[error("unknown IndustrialComplexDevelopmentStage wire value: {0:?}")]
    Unknown(String),
}
