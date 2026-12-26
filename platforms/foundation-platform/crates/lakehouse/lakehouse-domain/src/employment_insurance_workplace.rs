//! 근로복지공단 고용·산재보험 가입 현황, one row per workplace of each edition, keyed to a PNU found from its address.
//!
//! It is the one government file that says an industry (한국표준산업분류 11차) for a workplace. Neither the business
//! registration number nor the workplace management number (which holds it) is kept: `business_first_line` says which
//! rows are one business, and nothing else.

use crate::lakehouse::{LakehouseColumn, LakehouseTableContract};
use crate::registered_factory::{column, placed_editions};

const SILVER_EMPLOYMENT_INSURANCE_WORKPLACE_COLUMNS: &[LakehouseColumn] = &[
    column("company_name", "string", false),
    column("workplace_address_raw", "string", false),
    // Five digits, the leading zeros the provider drops put back; null where the file gives none.
    column("industry_code", "string", false),
    // 상시근로자수, as reported to each of the two insurances.
    column("employment_worker_count", "int", false),
    column("accident_worker_count", "int", false),
    // The first line of the edition with the row's business registration number.
    column("business_first_line", "int", false),
    column("pnu", "string", false),
    // The step that found the PNU, as silver.registered_factory's.
    column("pnu_basis", "string", false),
    column("pnu_unresolved_reason", "string", false),
    column("register_pnu", "string", false),
    column("pnu_candidate_count", "int", false),
    column("legal_dong_code", "string", false),
    column("source_record_id", "string", true),
    // Counts on through the members of the zip.
    column("source_line_number", "int", true),
    column("source_snapshot_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
];

/// Every workplace of every loaded edition of the employment and accident insurance file.
pub const SILVER_EMPLOYMENT_INSURANCE_WORKPLACE: LakehouseTableContract = placed_editions(
    "silver.employment_insurance_workplace",
    SILVER_EMPLOYMENT_INSURANCE_WORKPLACE_COLUMNS,
);
