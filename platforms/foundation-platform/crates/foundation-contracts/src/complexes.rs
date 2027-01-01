//! The industrial complexes. The lane that writes the answers and the service that gives them share their shape.
//!
//! What is null its source does not say.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::catalog::{
    IndustrialComplexDevelopmentStageValue, IndustrialComplexKindValue,
    IndustrialComplexLotSalesStatusValue,
};

/// An industrial complex, or a part of one, as the list of them has it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct ComplexLine {
    /// Its id.
    pub complex_id: String,
    /// Its number in 산업입지정보시스템.
    pub official_complex_code: String,
    /// Its name.
    pub name: String,
    /// What kind of complex it is.
    #[schema(value_type = IndustrialComplexKindValue)]
    pub kind: String,
    /// How far the making of its site is: made (`site_completed`), being made, being prepared, or its land being bought.
    #[schema(value_type = Option<IndustrialComplexDevelopmentStageValue>)]
    pub development_stage: Option<String>,
    /// The code of its 시도.
    pub sido_code: Option<String>,
    /// The name of its 시도.
    pub sido_name: Option<String>,
    /// The code of its 시군구.
    pub sigungu_code: Option<String>,
    /// Its address in its source's words. One complex may lie in several 시군구.
    pub address_text: Option<String>,
    /// Longitude of the middle of its boundary; null without one.
    pub lon: Option<f64>,
    /// Latitude of the same point.
    pub lat: Option<f64>,
    /// Its area in square metres, as exact decimal text.
    pub official_area_sqm: Option<String>,
    /// How far the sale of its lots is, apart from `development_stage`.
    #[schema(value_type = Option<IndustrialComplexLotSalesStatusValue>)]
    pub lot_sales_status: Option<String>,
    /// Its level in the tree of 산업입지정보시스템: 0 a complex, 1 or 2 a part of one. Who counts or sums complexes takes
    /// those of 0 and null, for a complex counts its parts.
    pub hierarchy_level: Option<i64>,
    /// The number of the complex it is a part of, where that is known.
    pub parent_official_complex_code: Option<String>,
    /// The ids of its parts, of either level. Of a complex drawn by its parts, a parcel in it names one of these.
    #[serde(default)]
    pub part_complex_ids: Vec<String>,
}

/// An industrial complex, or a part of one, with all that is known of it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct Complex {
    /// What the list has of it.
    #[serde(flatten)]
    pub line: ComplexLine,
    /// Its source's own word for `kind`.
    pub kind_raw: Option<String>,
    /// Its source's own word for `development_stage`.
    pub status_raw: Option<String>,
    /// How much of its site is made, in percent, as exact decimal text; `0.00` is one not begun.
    pub development_progress_percent: Option<String>,
    /// Its source's own word for `lot_sales_status`.
    pub lot_sales_status_raw: Option<String>,
    /// Who manages it.
    pub management_agency_name: Option<String>,
    /// Who made it.
    pub developer_name: Option<String>,
    /// The day it was designated, `YYYY-MM-DD`.
    pub designated_date: Option<String>,
    /// The day the making of its site began.
    pub construction_start_date: Option<String>,
    /// The day its site was approved as made.
    pub completion_date: Option<String>,
    /// The time its making takes in its source's words, mostly `YYYY-MM~YYYY-MM`.
    pub business_period_raw: Option<String>,
    /// The first month of that, `YYYY-MM`; null where the words name no months.
    pub business_period_start_month: Option<String>,
    /// The last month of it.
    pub business_period_end_month: Option<String>,
    /// The law it was designated under, in its source's words.
    pub designation_basis_law_raw: Option<String>,
    /// How it is made, in its source's words.
    pub development_method_raw: Option<String>,
    /// What it is made for, in its source's words.
    pub development_purpose_raw: Option<String>,
    /// The industries it is made for, in its source's words.
    pub invited_industries_raw: Option<String>,
    /// How `parent_official_complex_code` is known: `official`, its source says it; `inferred_code_scheme`, by its own number.
    pub parent_method: Option<String>,
    /// What its notices say; null where none was read.
    pub document_facts: Option<ComplexFacts>,
}

/// What the notices of an industrial complex say, each by the newest notice that says it.
///
/// The two tables of areas divide the complex by different laws: neither replaces the other, and they are not summed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct ComplexFacts {
    /// 용지별 면적, of its 토지이용계획.
    pub land_use: Option<NoticeAreas>,
    /// 관리 구역별 면적, of its 관리기본계획.
    pub management_zones: Option<NoticeAreas>,
    /// The notice that lists its 유치업종.
    pub industries: Option<NoticePages>,
}

/// A table of areas of a notice.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct NoticeAreas {
    /// The notice.
    pub notice: Notice,
    /// A newer one that may say otherwise.
    pub newer_unread_notice: Option<NewerNotice>,
    /// How its total stands against the area of the register. `official`: it is that area. `newer_than_official`: it
    /// changes that area, and is dated after the register. `unread`: neither is so, and only the notice is told.
    pub standing: String,
    /// `land_use_plan` or `management_plan`; null when unread.
    pub plan: Option<String>,
    /// Its total in square metres; null when unread.
    pub total_m2: Option<f64>,
    /// The area of the register, when the notice is newer than that.
    pub register: Option<RegisterArea>,
    /// Its rows.
    pub rows: Vec<NoticeArea>,
    /// Its pages.
    pub excerpt: Option<Excerpt>,
}

/// A notice that lists industries.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
pub struct NoticePages {
    /// The notice.
    pub notice: Notice,
    /// A newer one that may say otherwise.
    pub newer_unread_notice: Option<NewerNotice>,
    /// The pages that list them.
    pub excerpt: Option<Excerpt>,
}

/// A notice, as its publisher names it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
pub struct Notice {
    /// Its number.
    pub notice_number: Option<String>,
    /// Its name.
    pub notice_title: Option<String>,
    /// Its day, `YYYY-MM-DD`.
    pub notice_date: Option<String>,
    /// Its page at its publisher, with the whole of it.
    pub url: Option<String>,
}

/// A notice that is newer than the one that is told.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
pub struct NewerNotice {
    /// The notice.
    #[serde(flatten)]
    pub notice: Notice,
    /// Why it is not the one told: `unread`, it could not be read; `other_area`, its areas are of more or less than the
    /// complex.
    pub because: String,
}

/// The area the register has of a complex.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct RegisterArea {
    /// In square metres.
    pub area_m2: f64,
    /// The day the register is of.
    pub as_of: String,
}

/// A row of a notice's table.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, ToSchema)]
pub struct NoticeArea {
    /// What the area is for.
    pub label: String,
    /// The row it is a part of.
    pub parent: Option<String>,
    /// In square metres.
    pub area_m2: f64,
    /// Its share of the total, in percent, as the notice has it.
    pub ratio_pct: Option<f64>,
}

/// Pages of a notice, as a PDF of their own.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
pub struct Excerpt {
    /// The name of the PDF among the media: the SHA-256 of what it holds.
    pub sha256: String,
    /// The first page of the notice it has, from 1.
    pub first_page: i64,
    /// The last page it has.
    pub last_page: i64,
    /// Every page it has, where those between are not all in it.
    pub pages: Option<Vec<i64>>,
}
