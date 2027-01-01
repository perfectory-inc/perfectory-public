//! Bronze-to-JSONL normalization for the industrial-complex profile source.
//!
//! The Silver load (`run-industrial-complex-silver`) reads
//! `bronze.industrial_complexes_raw_jsonl`. The profile source carries the complex identity,
//! classification, dates, and area, but carries no administrative location at all. Rather than let
//! a producer paper over that with an empty string, an [`IndustrialComplexBronzeRawRow`] owns an
//! [`IndustrialComplexAddress`] by value: there is no row shape that can exist without a sourced
//! address text and its provenance.
//!
//! What the address may leave out is the administrative code. Region is not a requirement of this
//! pipeline today, and for one complex in 1,442 no source states a current district code at all;
//! the row writes `null` for `sido_code`, `sigungu_code`, and `primary_bjdong_code` rather than a
//! blank or a zero, and only [`IndustrialComplexAddress::try_new_without_administrative_code`]
//! produces that shape.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use lakehouse_domain::bronze_industrial_complexes_raw_jsonl_columns;
use serde_json::{Map as JsonMap, Value as JsonValue};
use thiserror::Error;

use crate::industrial_complex_hierarchy_plan::ComplexHierarchy;
use crate::silver_quality::{optional_string_json, timestamp_json};

/// Number of unresolved complex codes named in a [`IndustrialComplexBronzeRawPlanError`] message.
const MISSING_ADDRESS_SAMPLE_LIMIT: usize = 5;

/// Length of the city/county/district prefix inside a ten-digit administrative code.
const SIGUNGU_CODE_LEN: usize = 5;

/// How precise the administrative code an address source supplied actually is.
///
/// Korean legal-division codes are ten digits whatever they name: a city/county/district code is
/// the five-digit district followed by five zeros, and an eup/myeon/dong code fills all ten. Both
/// pass `^[0-9]{10}$`, so a shape check alone cannot tell them apart, and a sigungu code written
/// into a field named `primary_bjdong_code` is a lie the format cannot catch. Carrying the
/// granularity makes the difference part of the value instead of part of the reader's assumption.
///
/// This is not a data defect to be fixed later. An industrial complex is a polygon over many
/// eup/myeon/dong and sometimes over several provinces — `서울특별시 구로구 구로동, 금천구 가산동
/// 일원, 인천광역시 부평구 청천동 …` is one complex — so for most complexes there is no single
/// legal-dong to name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndustrialComplexAddressGranularity {
    /// The code names a city/county/district (`sigungu`); its last five digits are zeros.
    Sigungu,
    /// The code names an eup/myeon/dong (`bjdong`); its last five digits are not all zeros.
    LegalDong,
}

impl IndustrialComplexAddressGranularity {
    /// Returns the stable wire value used in the injected address resolution.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Sigungu => "sigungu",
            Self::LegalDong => "legal_dong",
        }
    }

    /// Parses a wire value from the injected address resolution.
    ///
    /// # Errors
    /// Returns [`IndustrialComplexBronzeRawPlanError::InvalidAddress`] for any other value. There
    /// is deliberately no default: a resolution that does not say how precise its code is has not
    /// said what the code means.
    pub fn from_wire(value: &str) -> Result<Self, IndustrialComplexBronzeRawPlanError> {
        match value.trim() {
            "sigungu" => Ok(Self::Sigungu),
            "legal_dong" => Ok(Self::LegalDong),
            other => Err(IndustrialComplexBronzeRawPlanError::InvalidAddress(
                format!(
                "administrative_code_granularity must be \"sigungu\" or \"legal_dong\": {other:?}"
            ),
            )),
        }
    }

    /// Returns whether a ten-digit administrative code has this granularity's shape.
    #[must_use]
    fn matches_code(self, administrative_code: &str) -> bool {
        let names_a_dong = !administrative_code.ends_with("00000");
        match self {
            Self::Sigungu => !names_a_dong,
            Self::LegalDong => names_a_dong,
        }
    }
}

/// A ten-digit administrative code together with what it actually names.
///
/// Private fields and one validating constructor, so holding a value of this type is evidence that
/// the code was checked: ten ASCII digits, a district prefix that is not all zeros, and a shape
/// that agrees with the declared granularity.
#[derive(Clone, Debug, Eq, PartialEq)]
struct SourcedAdministrativeCode {
    code: String,
    granularity: IndustrialComplexAddressGranularity,
}

impl SourcedAdministrativeCode {
    fn try_new(
        code: &str,
        granularity: IndustrialComplexAddressGranularity,
    ) -> Result<Self, IndustrialComplexBronzeRawPlanError> {
        let code = code.trim();
        if code.len() != 10 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(IndustrialComplexBronzeRawPlanError::InvalidAddress(
                format!("administrative_code must be exactly 10 ASCII digits: {code:?}"),
            ));
        }
        // `0000000000` is ten ASCII digits and ends in five zeros, so both checks below would pass
        // it and the row would carry `sido_code` `00` — a filler that reads as a real province.
        // No Korean district code starts with `00`, so an all-zero district prefix is not a code
        // that was found anywhere; it is one that was made up in place of `null`.
        if code[0..SIGUNGU_CODE_LEN].bytes().all(|byte| byte == b'0') {
            return Err(IndustrialComplexBronzeRawPlanError::InvalidAddress(
                format!(
                    "administrative_code {code:?} has an all-zero district prefix, which names no \
                     district; an unknown location is null, not a zero code"
                ),
            ));
        }
        // The shape check is what makes the granularity evidence rather than a label. A sigungu
        // code declared `legal_dong` would otherwise put five zeros into the dong position and
        // read downstream as "dong 00000 of this district".
        if !granularity.matches_code(code) {
            return Err(IndustrialComplexBronzeRawPlanError::InvalidAddress(
                format!(
                    "administrative_code {code:?} does not have {} granularity: a sigungu code \
                     ends in five zeros and a legal-dong code does not",
                    granularity.wire_name()
                ),
            ));
        }
        Ok(Self {
            code: code.to_owned(),
            granularity,
        })
    }
}

/// Administrative location of one industrial complex, proven by an external address source.
///
/// The fields are private and the only constructors validate every one of them, so a value of this
/// type is evidence that a location was sourced. `sido_code` and `sigungu_code` are derived from
/// the administrative code rather than accepted separately, which is the same derivation the
/// Catalog handoff uses and leaves no way to inject three mutually inconsistent codes.
///
/// The administrative code itself is optional and the address text is not. A complex whose official
/// address text every source publishes but whose district code no source states is representable —
/// [`Self::try_new_without_administrative_code`] is the only way to build one, and the resulting
/// row writes `null` for all three code columns. There is no constructor that accepts a blank or
/// zero code, so "unknown" cannot be spelled as a value.
///
/// [`Self::primary_bjdong_code`] returns `Option` because a sigungu-granularity source has not
/// named a legal dong. That is the whole point: the only way to put a value in the
/// `primary_bjdong_code` column is to hold a code that actually names one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndustrialComplexAddress {
    administrative_code: Option<SourcedAdministrativeCode>,
    address_text: String,
    source_dataset: String,
    source_record_id: String,
}

impl IndustrialComplexAddress {
    /// Builds a validated address whose source named an administrative code.
    ///
    /// # Errors
    /// Returns [`IndustrialComplexBronzeRawPlanError::InvalidAddress`] when the administrative code
    /// is not exactly ten ASCII digits, when its district prefix is all zeros, when the code's
    /// shape contradicts the declared granularity, or when the address text or either provenance
    /// field is blank.
    pub fn try_new(
        administrative_code: &str,
        granularity: IndustrialComplexAddressGranularity,
        address_text: &str,
        source_dataset: &str,
        source_record_id: &str,
    ) -> Result<Self, IndustrialComplexBronzeRawPlanError> {
        let administrative_code =
            SourcedAdministrativeCode::try_new(administrative_code, granularity)?;
        Self::build(
            Some(administrative_code),
            address_text,
            source_dataset,
            source_record_id,
        )
    }

    /// Builds a validated address whose source published the words but no administrative code.
    ///
    /// The absence has to be stated by calling this constructor rather than by passing something
    /// empty to [`Self::try_new`]: an argument that could be blank is an argument a caller can
    /// leave blank by accident, and the whole point is that "we do not know" is a different fact
    /// from any code.
    ///
    /// # Errors
    /// Returns [`IndustrialComplexBronzeRawPlanError::InvalidAddress`] when the address text or
    /// either provenance field is blank. The address text stays required: this loosening is about
    /// the region codes, not about locations nobody published at all.
    pub fn try_new_without_administrative_code(
        address_text: &str,
        source_dataset: &str,
        source_record_id: &str,
    ) -> Result<Self, IndustrialComplexBronzeRawPlanError> {
        Self::build(None, address_text, source_dataset, source_record_id)
    }

    fn build(
        administrative_code: Option<SourcedAdministrativeCode>,
        address_text: &str,
        source_dataset: &str,
        source_record_id: &str,
    ) -> Result<Self, IndustrialComplexBronzeRawPlanError> {
        Ok(Self {
            administrative_code,
            address_text: require_address_part("address_text", address_text)?,
            source_dataset: require_address_part("address_source_dataset", source_dataset)?,
            source_record_id: require_address_part("address_source_record_id", source_record_id)?,
        })
    }

    /// Returns the two-digit province/city code derived from the administrative code.
    #[must_use]
    pub fn sido_code(&self) -> Option<&str> {
        self.administrative_code
            .as_ref()
            .map(|sourced| &sourced.code[0..2])
    }

    /// Returns the five-digit city/county/district code derived from the administrative code.
    #[must_use]
    pub fn sigungu_code(&self) -> Option<&str> {
        self.administrative_code
            .as_ref()
            .map(|sourced| &sourced.code[0..SIGUNGU_CODE_LEN])
    }

    /// Returns the ten-digit legal-dong code, or `None` when the source named only a district or
    /// no code at all.
    #[must_use]
    pub fn primary_bjdong_code(&self) -> Option<&str> {
        let sourced = self.administrative_code.as_ref()?;
        match sourced.granularity {
            IndustrialComplexAddressGranularity::LegalDong => Some(sourced.code.as_str()),
            IndustrialComplexAddressGranularity::Sigungu => None,
        }
    }

    /// Returns the ten-digit administrative code exactly as the source supplied it, when there was
    /// one.
    #[must_use]
    pub fn administrative_code(&self) -> Option<&str> {
        self.administrative_code
            .as_ref()
            .map(|sourced| sourced.code.as_str())
    }

    /// Returns how precise [`Self::administrative_code`] is, when there is one.
    #[must_use]
    pub fn granularity(&self) -> Option<IndustrialComplexAddressGranularity> {
        self.administrative_code
            .as_ref()
            .map(|sourced| sourced.granularity)
    }

    /// Returns the official address text.
    #[must_use]
    pub const fn address_text(&self) -> &str {
        self.address_text.as_str()
    }

    /// Returns the dataset the address was read from.
    #[must_use]
    pub const fn source_dataset(&self) -> &str {
        self.source_dataset.as_str()
    }

    /// Returns the record id the address was read from inside [`Self::source_dataset`].
    #[must_use]
    pub const fn source_record_id(&self) -> &str {
        self.source_record_id.as_str()
    }
}

/// Injected `official_complex_code` to [`IndustrialComplexAddress`] resolution, with what the same
/// ILIS source says of each complex's place in its tree.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IndustrialComplexAddressBook {
    entries: BTreeMap<String, IndustrialComplexAddress>,
    hierarchy: BTreeMap<String, ComplexHierarchy>,
}

impl IndustrialComplexAddressBook {
    /// Builds an empty address book.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one resolution.
    ///
    /// # Errors
    /// Returns [`IndustrialComplexBronzeRawPlanError::DuplicateAddress`] when the same
    /// `official_complex_code` is resolved twice, because the second entry would silently win.
    pub fn insert(
        &mut self,
        official_complex_code: &str,
        address: IndustrialComplexAddress,
    ) -> Result<(), IndustrialComplexBronzeRawPlanError> {
        let key = require_address_part("official_complex_code", official_complex_code)?;
        if self.entries.contains_key(&key) {
            return Err(IndustrialComplexBronzeRawPlanError::DuplicateAddress(key));
        }
        self.entries.insert(key, address);
        Ok(())
    }

    /// Returns the resolution for one `official_complex_code`.
    #[must_use]
    pub fn get(&self, official_complex_code: &str) -> Option<&IndustrialComplexAddress> {
        self.entries.get(official_complex_code)
    }

    /// Records one complex's place in the tree; a later record for the same code replaces it.
    pub fn insert_hierarchy(&mut self, official_complex_code: &str, hierarchy: ComplexHierarchy) {
        self.hierarchy
            .insert(official_complex_code.trim().to_owned(), hierarchy);
    }

    /// Returns one complex's place in the tree, or `None` when the source said nothing of it.
    #[must_use]
    pub fn hierarchy(&self, official_complex_code: &str) -> Option<&ComplexHierarchy> {
        self.hierarchy.get(official_complex_code)
    }

    /// Returns the number of resolutions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the address book holds no resolutions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One decoded row of the industrial-complex profile Bronze table.
///
/// Every optional field is `None` when the source cell was blank; blank is never carried forward as
/// an empty string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndustrialComplexBronzeSourceRecord {
    /// Source-side official industrial-complex code (`krihs_irstt_code`).
    pub official_complex_code: String,
    /// Official industrial-complex name (`krihs_irstt_nm`).
    pub complex_name: String,
    /// Source classification label (`lrstt_ty`).
    pub complex_kind_label: String,
    /// Source status label (`make_sttus_nm`).
    pub status_label: String,
    /// Managing agency name (`manage_instt_nm`).
    pub management_agency_name: Option<String>,
    /// Developing operator name (`bsms_opertn_entrps_nm`).
    pub developer_name: Option<String>,
    /// Designation date (`appn_de`), `yyyymmdd` or `yyyy-mm-dd`.
    pub designated_date_raw: Option<String>,
    /// Site-works start date (`strwrk_de`), `yyyymmdd` or `yyyy-mm-dd`.
    pub construction_start_date_raw: Option<String>,
    /// Completion confirmation date (`compet_cnfm_de`), `yyyymmdd` or `yyyy-mm-dd`.
    pub completion_date_raw: Option<String>,
    /// Official designated area in square meters (`appn_ar`).
    pub official_area_sqm_raw: Option<String>,
    /// Site-formation progress percentage (`make_procs_rt`).
    pub development_progress_percent_raw: Option<String>,
    /// Source lot-sales status label (`lttot_sttus_nm`).
    pub lot_sales_status_label: Option<String>,
    /// Business period (`bsms_pd`), normally `YYYY-MM~YYYY-MM`.
    pub business_period_raw: Option<String>,
    /// Statute the designation was made under (`appn_basis_law`).
    pub designation_basis_law_raw: Option<String>,
    /// Development method (`devlop_mth`).
    pub development_method_raw: Option<String>,
    /// Stated development purpose (`make_purps_cn`).
    pub development_purpose_raw: Option<String>,
    /// Industry types the complex set out to attract (`invite_upj`).
    pub invited_industries_raw: Option<String>,
    /// Snapshot month of the source table (`sta_ym`), `yyyymm`.
    pub snapshot_period: String,
    /// One-based row number inside the decoded sheet, used only in error messages.
    pub source_row_number: u64,
}

/// Input required to normalize decoded profile rows into Bronze JSONL rows.
pub struct IndustrialComplexBronzeRawRowsInput<'a> {
    /// Decoded source rows in sheet order.
    pub records: &'a [IndustrialComplexBronzeSourceRecord],
    /// Injected administrative locations keyed by `official_complex_code`.
    pub addresses: &'a IndustrialComplexAddressBook,
    /// Bronze object key the rows were decoded from, used as row lineage.
    pub bronze_object_key: &'a str,
    /// Bronze source slug, used as the `source_snapshot_id` prefix.
    pub source_slug: &'a str,
    /// UTC timestamp when the rows entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// One `bronze.industrial_complexes_raw_jsonl` record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndustrialComplexBronzeRawRow {
    /// Source-side official industrial-complex code.
    pub official_complex_code: String,
    /// Official industrial-complex name.
    pub complex_name: String,
    /// `lrstt_ty` as the source wrote it, trimmed. The source states it for every complex.
    pub complex_kind_raw: String,
    /// `make_sttus_nm` as the source wrote it, trimmed. The source states it for every complex.
    pub status_raw: String,
    /// Sourced administrative location; a row without one cannot be built.
    pub address: IndustrialComplexAddress,
    /// Managing agency name.
    pub management_agency_name: Option<String>,
    /// Developing operator name.
    pub developer_name: Option<String>,
    /// Designation date as `yyyy-mm-dd`.
    pub designated_date: Option<String>,
    /// Site-works start date as `yyyy-mm-dd`.
    pub construction_start_date: Option<String>,
    /// Completion confirmation date as `yyyy-mm-dd`.
    pub completion_date: Option<String>,
    /// Official designated area in square meters with two decimal places.
    pub official_area_sqm: Option<String>,
    /// Site-formation progress percentage with two decimal places, `0.00` to `100.00`.
    pub development_progress_percent: Option<String>,
    /// `lttot_sttus_nm` as the source wrote it, trimmed; `None` when the cell was blank.
    pub lot_sales_status_raw: Option<String>,
    /// Business period exactly as the source wrote it.
    pub business_period_raw: Option<String>,
    /// First month of the business period as `yyyy-MM`, when the raw text parses.
    pub business_period_start_month: Option<String>,
    /// Last month of the business period as `yyyy-MM`, when the raw text parses.
    pub business_period_end_month: Option<String>,
    /// Statute the designation was made under, verbatim.
    pub designation_basis_law_raw: Option<String>,
    /// Development method, verbatim.
    pub development_method_raw: Option<String>,
    /// Stated development purpose, verbatim.
    pub development_purpose_raw: Option<String>,
    /// Industry types the complex set out to attract, verbatim.
    pub invited_industries_raw: Option<String>,
    /// Where the complex sits in ILIS's tree; empty when ILIS said nothing of it.
    pub hierarchy: ComplexHierarchy,
    /// Stable lineage id pointing at the Bronze object and the source row key.
    pub source_record_id: String,
    /// Source-snapshot lineage id derived from the source slug and snapshot month.
    pub source_snapshot_id: String,
    /// UTC timestamp from which this fact is valid, derived from the snapshot month.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when this fact entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// Error returned while normalizing profile rows into Bronze JSONL rows.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum IndustrialComplexBronzeRawPlanError {
    /// A source field cannot be represented as a Bronze JSONL value.
    #[error("invalid industrial-complex Bronze row: {0}")]
    InvalidInput(String),
    /// An injected address failed validation.
    #[error("invalid industrial-complex address resolution: {0}")]
    InvalidAddress(String),
    /// The same `official_complex_code` was resolved twice by the address source.
    #[error("duplicate industrial-complex address resolution for official_complex_code {0}")]
    DuplicateAddress(String),
    /// The same `official_complex_code` appears twice in the Bronze source.
    #[error("duplicate industrial-complex source row for official_complex_code {0}")]
    DuplicateSourceRow(String),
    /// The source rows carry more than one snapshot month.
    #[error("industrial-complex Bronze source mixes snapshot periods: {0}")]
    MixedSnapshotPeriods(String),
    /// At least one source row has no injected address.
    #[error(
        "{missing_count} of {row_count} industrial-complex rows have no sourced address \
         (official_complex_code {sample}); an industrial complex without a sourced location is \
         not representable, so nothing was written"
    )]
    MissingAddresses {
        /// Number of source rows with no resolution.
        missing_count: usize,
        /// Number of source rows examined.
        row_count: usize,
        /// First few unresolved `official_complex_code` values.
        sample: String,
    },
    /// A JSONL column has no mapping to a row field.
    #[error("bronze.industrial_complexes_raw_jsonl column {0} has no producer mapping")]
    UnmappedColumn(String),
    /// JSON serialization failed.
    #[error("failed to serialize industrial-complex Bronze row: {0}")]
    Serialization(String),
}

/// Normalizes decoded profile rows into `bronze.industrial_complexes_raw_jsonl` rows.
///
/// # Errors
/// Returns [`IndustrialComplexBronzeRawPlanError`] when the source is empty, mixes snapshot
/// months, repeats an `official_complex_code`, carries a date the contract does not
/// admit, or when any row has no injected address.
pub fn normalize_industrial_complex_bronze_raw_rows(
    input: &IndustrialComplexBronzeRawRowsInput<'_>,
) -> Result<Vec<IndustrialComplexBronzeRawRow>, IndustrialComplexBronzeRawPlanError> {
    if input.records.is_empty() {
        return Err(IndustrialComplexBronzeRawPlanError::InvalidInput(
            "Bronze source decoded zero rows".to_owned(),
        ));
    }
    let bronze_object_key = require_text("bronze_object_key", input.bronze_object_key)?;
    let source_slug = require_text("source_slug", input.source_slug)?;
    let snapshot_period = single_snapshot_period(input.records)?;
    let source_snapshot_id = format!("{source_slug}-{snapshot_period}");
    let valid_from_utc = snapshot_period_start_utc(snapshot_period.as_str())?;

    assert_addresses_are_sourced(input)?;

    let mut seen_codes = BTreeSet::<String>::new();
    let mut rows = Vec::with_capacity(input.records.len());
    for record in input.records {
        let official_complex_code = require_row_text(
            record,
            "official_complex_code",
            record.official_complex_code.as_str(),
        )?;
        if !seen_codes.insert(official_complex_code.clone()) {
            return Err(IndustrialComplexBronzeRawPlanError::DuplicateSourceRow(
                official_complex_code,
            ));
        }
        let address = input
            .addresses
            .get(official_complex_code.as_str())
            .ok_or_else(|| IndustrialComplexBronzeRawPlanError::MissingAddresses {
                missing_count: 1,
                row_count: input.records.len(),
                sample: official_complex_code.clone(),
            })?
            .clone();
        let hierarchy = input
            .addresses
            .hierarchy(official_complex_code.as_str())
            .cloned()
            .unwrap_or_default();

        rows.push(normalize_one_row(
            record,
            official_complex_code,
            address,
            hierarchy,
            &RowLineage {
                bronze_object_key: bronze_object_key.as_str(),
                source_snapshot_id: source_snapshot_id.as_str(),
                valid_from_utc,
                ingested_at_utc: input.ingested_at_utc,
            },
        )?);
    }
    Ok(rows)
}

/// Lineage every row of one export shares.
struct RowLineage<'a> {
    bronze_object_key: &'a str,
    source_snapshot_id: &'a str,
    valid_from_utc: DateTime<Utc>,
    ingested_at_utc: DateTime<Utc>,
}

/// Turns one decoded source record into one Bronze JSONL row.
fn normalize_one_row(
    record: &IndustrialComplexBronzeSourceRecord,
    official_complex_code: String,
    address: IndustrialComplexAddress,
    hierarchy: ComplexHierarchy,
    lineage: &RowLineage<'_>,
) -> Result<IndustrialComplexBronzeRawRow, IndustrialComplexBronzeRawPlanError> {
    // Parsed once and destructured, so the two derived columns cannot come from two different
    // readings of the same text: they are the halves of one parse or they are both absent.
    let business_period = business_period_months(record.business_period_raw.as_deref());
    let bronze_object_key = lineage.bronze_object_key;

    Ok(IndustrialComplexBronzeRawRow {
        source_record_id: format!(
            "foundation-platform:bronze:{bronze_object_key}#{official_complex_code}"
        ),
        complex_name: require_row_text(record, "complex_name", record.complex_name.as_str())?,
        // The source's words as they are: a word not seen before is a fact about the complex, so it
        // reaches the screen rather than stopping the load.
        complex_kind_raw: require_row_text(
            record,
            "complex_kind_raw",
            record.complex_kind_label.as_str(),
        )?,
        status_raw: require_row_text(record, "status_raw", record.status_label.as_str())?,
        official_complex_code,
        address,
        management_agency_name: optional_text(record.management_agency_name.as_deref()),
        developer_name: optional_text(record.developer_name.as_deref()),
        designated_date: normalize_optional_date(
            record,
            "designated_date",
            record.designated_date_raw.as_deref(),
        )?,
        // The same parser the designation date goes through, deliberately. `strwrk_de` has the
        // identical `yyyymmdd` shape, and a second date parser is a second place for the two to
        // disagree about what a date is.
        construction_start_date: normalize_optional_date(
            record,
            "construction_start_date",
            record.construction_start_date_raw.as_deref(),
        )?,
        completion_date: normalize_optional_date(
            record,
            "completion_date",
            record.completion_date_raw.as_deref(),
        )?,
        official_area_sqm: normalize_optional_area(
            record,
            record.official_area_sqm_raw.as_deref(),
        )?,
        development_progress_percent: normalize_optional_progress_percent(
            record,
            record.development_progress_percent_raw.as_deref(),
        )?,
        lot_sales_status_raw: optional_text(record.lot_sales_status_label.as_deref()),
        business_period_start_month: business_period.as_ref().map(|(start, _)| start.clone()),
        business_period_end_month: business_period.map(|(_, end)| end),
        business_period_raw: optional_text(record.business_period_raw.as_deref()),
        designation_basis_law_raw: optional_text(record.designation_basis_law_raw.as_deref()),
        development_method_raw: optional_text(record.development_method_raw.as_deref()),
        development_purpose_raw: optional_text(record.development_purpose_raw.as_deref()),
        invited_industries_raw: optional_text(record.invited_industries_raw.as_deref()),
        hierarchy,
        source_snapshot_id: lineage.source_snapshot_id.to_owned(),
        valid_from_utc: lineage.valid_from_utc,
        ingested_at_utc: lineage.ingested_at_utc,
    })
}

/// Serializes one row as a single-line `bronze.industrial_complexes_raw_jsonl` record.
///
/// The emitted keys are exactly the exported transport columns, so a new Silver column that the
/// Spark job does not derive fails here instead of surfacing as a missing-column Spark error.
///
/// # Errors
/// Returns [`IndustrialComplexBronzeRawPlanError`] when a transport column has no mapping or JSON
/// serialization fails.
pub fn industrial_complex_bronze_raw_row_to_jsonl(
    row: &IndustrialComplexBronzeRawRow,
) -> Result<String, IndustrialComplexBronzeRawPlanError> {
    let mut record = JsonMap::new();
    for column in bronze_industrial_complexes_raw_jsonl_columns() {
        let value = column_value(row, column).ok_or_else(|| {
            IndustrialComplexBronzeRawPlanError::UnmappedColumn(column.to_owned())
        })?;
        record.insert(column.to_owned(), value);
    }
    serde_json::to_string(&JsonValue::Object(record))
        .map_err(|error| IndustrialComplexBronzeRawPlanError::Serialization(error.to_string()))
}

fn column_value(row: &IndustrialComplexBronzeRawRow, column: &str) -> Option<JsonValue> {
    let value = match column {
        "official_complex_code" => JsonValue::String(row.official_complex_code.clone()),
        "complex_name" => JsonValue::String(row.complex_name.clone()),
        "complex_kind_raw" => JsonValue::String(row.complex_kind_raw.clone()),
        "status_raw" => JsonValue::String(row.status_raw.clone()),
        // All three are `null` when no source stated an administrative code, and `sido_code` and
        // `sigungu_code` carry only what a real code derives into. `primary_bjdong_code` is `null`
        // even when a code exists, unless that code actually names a dong. Never `""` and never a
        // zero code: `required: false` on these columns in the `silver.industrial_complex`
        // contract is what makes the honest answer representable.
        "sido_code" => optional_str_json(row.address.sido_code()),
        "sigungu_code" => optional_str_json(row.address.sigungu_code()),
        "primary_bjdong_code" => optional_str_json(row.address.primary_bjdong_code()),
        "address_text" => JsonValue::String(row.address.address_text().to_owned()),
        "management_agency_name" => optional_string_json(row.management_agency_name.as_ref()),
        "developer_name" => optional_string_json(row.developer_name.as_ref()),
        "designated_date" => optional_string_json(row.designated_date.as_ref()),
        "construction_start_date" => optional_string_json(row.construction_start_date.as_ref()),
        "completion_date" => optional_string_json(row.completion_date.as_ref()),
        "official_area_sqm" => optional_string_json(row.official_area_sqm.as_ref()),
        "development_progress_percent" => {
            optional_string_json(row.development_progress_percent.as_ref())
        }
        "lot_sales_status_raw" => optional_string_json(row.lot_sales_status_raw.as_ref()),
        "business_period_raw" => optional_string_json(row.business_period_raw.as_ref()),
        "business_period_start_month" => {
            optional_string_json(row.business_period_start_month.as_ref())
        }
        "business_period_end_month" => optional_string_json(row.business_period_end_month.as_ref()),
        "designation_basis_law_raw" => optional_string_json(row.designation_basis_law_raw.as_ref()),
        "development_method_raw" => optional_string_json(row.development_method_raw.as_ref()),
        "development_purpose_raw" => optional_string_json(row.development_purpose_raw.as_ref()),
        "invited_industries_raw" => optional_string_json(row.invited_industries_raw.as_ref()),
        "hierarchy_level" => row.hierarchy.level.map_or(JsonValue::Null, JsonValue::from),
        "parent_official_complex_code" => {
            optional_str_json(row.hierarchy.parent.as_ref().map(|(code, _)| code.as_str()))
        }
        "parent_method" => optional_str_json(
            row.hierarchy
                .parent
                .as_ref()
                .map(|(_, method)| method.wire_name()),
        ),
        "source_record_id" => JsonValue::String(row.source_record_id.clone()),
        "source_snapshot_id" => JsonValue::String(row.source_snapshot_id.clone()),
        "valid_from_utc" => JsonValue::String(timestamp_json(row.valid_from_utc)),
        "ingested_at_utc" => JsonValue::String(timestamp_json(row.ingested_at_utc)),
        _ => return None,
    };
    Some(value)
}

fn assert_addresses_are_sourced(
    input: &IndustrialComplexBronzeRawRowsInput<'_>,
) -> Result<(), IndustrialComplexBronzeRawPlanError> {
    let missing = input
        .records
        .iter()
        .map(|record| record.official_complex_code.trim())
        .filter(|code| input.addresses.get(code).is_none())
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    Err(IndustrialComplexBronzeRawPlanError::MissingAddresses {
        missing_count: missing.len(),
        row_count: input.records.len(),
        sample: missing
            .iter()
            .take(MISSING_ADDRESS_SAMPLE_LIMIT)
            .copied()
            .collect::<Vec<_>>()
            .join(", "),
    })
}

fn single_snapshot_period(
    records: &[IndustrialComplexBronzeSourceRecord],
) -> Result<String, IndustrialComplexBronzeRawPlanError> {
    let periods = records
        .iter()
        .map(|record| record.snapshot_period.trim().to_owned())
        .collect::<BTreeSet<_>>();
    let mut periods = periods.into_iter();
    let (Some(period), None) = (periods.next(), periods.next()) else {
        return Err(IndustrialComplexBronzeRawPlanError::MixedSnapshotPeriods(
            records
                .iter()
                .map(|record| record.snapshot_period.trim().to_owned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", "),
        ));
    };
    Ok(period)
}

fn snapshot_period_start_utc(
    period: &str,
) -> Result<DateTime<Utc>, IndustrialComplexBronzeRawPlanError> {
    let invalid = || {
        IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "snapshot_period must be yyyymm: {period:?}"
        ))
    };
    if period.len() != 6 || !period.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let year = period[0..4].parse::<i32>().map_err(|_| invalid())?;
    let month = period[4..6].parse::<u32>().map_err(|_| invalid())?;
    NaiveDate::from_ymd_opt(year, month, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|naive| naive.and_utc())
        .ok_or_else(invalid)
}

fn normalize_optional_date(
    record: &IndustrialComplexBronzeSourceRecord,
    column: &str,
    raw: Option<&str>,
) -> Result<Option<String>, IndustrialComplexBronzeRawPlanError> {
    let Some(raw) = optional_text(raw) else {
        return Ok(None);
    };
    let invalid = || {
        IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "row {} official_complex_code {}: {column} must be yyyymmdd or yyyy-mm-dd: {raw:?}",
            record.source_row_number,
            record.official_complex_code.trim()
        ))
    };
    let digits = raw.replace('-', "");
    if digits.len() != 8 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let year = digits[0..4].parse::<i32>().map_err(|_| invalid())?;
    let month = digits[4..6].parse::<u32>().map_err(|_| invalid())?;
    let day = digits[6..8].parse::<u32>().map_err(|_| invalid())?;
    let date = NaiveDate::from_ymd_opt(year, month, day).ok_or_else(invalid)?;
    Ok(Some(date.format("%Y-%m-%d").to_string()))
}

/// Normalizes `appn_ar` to two decimal places.
///
/// A blank cell and a recorded `0` are both `None`: the Silver contract admits an absent area but
/// gates `official_area_sqm > 0`, and no industrial complex occupies zero square meters. A negative
/// area is a decode error, not an absence, so it fails.
fn normalize_optional_area(
    record: &IndustrialComplexBronzeSourceRecord,
    raw: Option<&str>,
) -> Result<Option<String>, IndustrialComplexBronzeRawPlanError> {
    let Some(raw) = optional_text(raw) else {
        return Ok(None);
    };
    let invalid = || {
        IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "row {} official_complex_code {}: official_area_sqm must be a non-negative number: {raw:?}",
            record.source_row_number,
            record.official_complex_code.trim()
        ))
    };
    let parsed = raw.replace(',', "").parse::<f64>().map_err(|_| invalid())?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(invalid());
    }
    if parsed == 0.0 {
        return Ok(None);
    }
    Ok(Some(format!("{parsed:.2}")))
}

/// Normalizes `make_procs_rt` to two decimal places.
///
/// Unlike [`normalize_optional_area`], a recorded `0` is kept. Zero square meters is a defect —
/// nothing occupies no land — but zero percent progress is what 84 complexes in the measured table
/// actually report: `준비중` and `보상중` both average 0.0. Folding it to absence would turn "site
/// works have not started" into "the source said nothing".
///
/// Out of range is a decode error rather than an absence. The column is a percentage of one
/// complex's own site formation, so 120 is not a number the source can mean.
fn normalize_optional_progress_percent(
    record: &IndustrialComplexBronzeSourceRecord,
    raw: Option<&str>,
) -> Result<Option<String>, IndustrialComplexBronzeRawPlanError> {
    let Some(raw) = optional_text(raw) else {
        return Ok(None);
    };
    let invalid = || {
        IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "row {} official_complex_code {}: development_progress_percent must be a number \
             between 0 and 100: {raw:?}",
            record.source_row_number,
            record.official_complex_code.trim()
        ))
    };
    let parsed = raw.replace(',', "").parse::<f64>().map_err(|_| invalid())?;
    if !parsed.is_finite() || !(0.0..=100.0).contains(&parsed) {
        return Err(invalid());
    }
    Ok(Some(format!("{parsed:.2}")))
}

/// Splits `bsms_pd` into its start and end month, or returns `None` when it does not split.
///
/// The whole value is `YYYY-MM~YYYY-MM` for 1,440 of the 1,441 rows that have one. The remaining
/// row reads `2020-~2024-` — the years are there and the months are not — and there is nothing to
/// recover from it without choosing a month the source never wrote. That row keeps its raw text
/// and takes `None` here, which is why the two derived columns are `Option` and why they are
/// always `None` together: a start month beside an absent end month would describe a period that
/// nobody stated.
///
/// This never fails. A shape the split does not recognize is not a broken contract — the source is
/// entitled to write what it likes in a free-text period — and the raw column carries it either
/// way. The producer counts how many rows parsed so the ones that did not are visible in the export
/// summary rather than silently uniform.
fn business_period_months(raw: Option<&str>) -> Option<(String, String)> {
    let raw = optional_text(raw)?;
    let (start, end) = raw.split_once('~')?;
    Some((month_text(start)?, month_text(end)?))
}

/// Returns `yyyy-MM` when `value` is exactly that, and `None` otherwise.
fn month_text(value: &str) -> Option<String> {
    let value = value.trim();
    let (year, month) = value.split_once('-')?;
    let shaped = year.len() == 4
        && month.len() == 2
        && year.bytes().all(|byte| byte.is_ascii_digit())
        && month.bytes().all(|byte| byte.is_ascii_digit());
    if !shaped {
        return None;
    }
    // A month number outside 1..=12 is not a month, and passing it through would put a value into
    // a column whose whole promise is that it holds one.
    let month_number = month.parse::<u32>().ok()?;
    (1..=12).contains(&month_number).then(|| value.to_owned())
}

fn optional_str_json(value: Option<&str>) -> JsonValue {
    value.map_or(JsonValue::Null, |value| JsonValue::String(value.to_owned()))
}

fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn require_text(label: &str, value: &str) -> Result<String, IndustrialComplexBronzeRawPlanError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "{label} must be non-empty"
        )));
    }
    Ok(value.to_owned())
}

fn require_row_text(
    record: &IndustrialComplexBronzeSourceRecord,
    label: &str,
    value: &str,
) -> Result<String, IndustrialComplexBronzeRawPlanError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(IndustrialComplexBronzeRawPlanError::InvalidInput(format!(
            "row {}: {label} must be non-empty",
            record.source_row_number
        )));
    }
    Ok(value.to_owned())
}

fn require_address_part(
    label: &str,
    value: &str,
) -> Result<String, IndustrialComplexBronzeRawPlanError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(IndustrialComplexBronzeRawPlanError::InvalidAddress(
            format!("{label} must be non-empty"),
        ));
    }
    Ok(value.to_owned())
}
