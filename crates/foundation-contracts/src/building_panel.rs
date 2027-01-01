//! Public baked building panel shapes.
//! The Catalog runtime timestamp is intentionally absent; units reuse the canonical DTO.
use crate::catalog::UnitResponse;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Wire version of one baked building panel.
///
/// v8 is v7 with what the registers say of the whole site (`site`) and more of each building
/// (`is_annex`, `approval_date`, `height_m` and its elevators); v7 is v6 with the building's own name
/// (`dong_name`); v6 is v5 with the sewage facilities (`sewage_facilities`); v5 is v4 with the
/// register's division (`register_division_name`); v4 is v2 with the register's names beside its
/// codes (`purpose_name`, `structure_name`); v3 stays reserved for v2 without the unit prices. Every
/// version's fields: `contracts/by-pnu-documents`.
pub const BUILDING_DOCUMENT_SCHEMA_VERSION: &str = "foundation-platform.building_by_pnu_profile.v8";

/// The earlier versions v8 only adds optional fields to.
///
/// A served base of one of them takes v8 patches, and its documents stay served beside them until the next whole
/// generation. v3 has no record of its fields, so a v3 base is still rebaked whole.
pub const BUILDING_DOCUMENT_SCHEMA_EXPANDS: &[&str] = &[
    "foundation-platform.building_by_pnu_profile.v7",
    "foundation-platform.building_by_pnu_profile.v6",
    "foundation-platform.building_by_pnu_profile.v5",
    "foundation-platform.building_by_pnu_profile.v4",
    "foundation-platform.building_by_pnu_profile.v2",
];

/// Wire version of one page of a building document too large for one request.
///
/// The document's fields cut into pages, each naming its index and the page count. Its own schema,
/// so a reader that knows only the whole document refuses a page instead of taking it as whole.
pub const BUILDING_PAGE_SCHEMA_VERSION: &str = "foundation-platform.building_by_pnu_page.v5";

/// The earlier page versions a served generation may still answer with: v5 only adds optional fields to them.
pub const BUILDING_PAGE_SCHEMA_EXPANDS: &[&str] = &[
    "foundation-platform.building_by_pnu_page.v4",
    "foundation-platform.building_by_pnu_page.v3",
    "foundation-platform.building_by_pnu_page.v2",
    "foundation-platform.building_by_pnu_page.v1",
];

/// What the registers say of all the buildings of a parcel together: its 총괄표제부 where it has one,
/// else the cards of its 주건축물s. A value they leave empty, or wrote as 0, is absent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BuildingPanelSite {
    /// The floor area (연면적) of all of them, in square meters. The areas of `buildings` do not add up
    /// to it: a 주건축물's own counts in those of its 부속건축물s, which are listed too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_area_m2: Option<f64>,
    /// Parking spaces, indoor and outdoor, mechanical and not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parking_count: Option<u32>,
    /// 건폐율, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building_coverage_ratio: Option<f64>,
    /// 용적률, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_area_ratio: Option<f64>,
}

/// Canonical building response.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BuildingPanelBuilding {
    /// Stable foundation-platform identifier for the building.
    pub id: Uuid,
    /// Parcel that owns this building.
    pub parcel_id: Uuid,
    /// Natural key: the title-register record (관리대장 PK) this building was loaded from —
    /// the name a person calls the building by.
    pub register_pk: String,
    /// The register's division (대장구분명, 일반 or 집합) exactly as it wrote it. Absent when the
    /// register stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register_division_name: Option<String>,
    /// Whether the register has it as a 부속건축물, whose floor area its 주건축물's counts in. Absent
    /// when it does not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_annex: bool,
    /// The building's own name in its lot (동명칭, such as 가동 or 창고동) as the register wrote it.
    /// Absent when the register stated none, or a person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dong_name: Option<String>,
    /// Source building purpose code. `null` when the register stated nothing.
    pub purpose_code: Option<String>,
    /// The register's name for `purpose_code` (주용도코드명) exactly as it wrote it. Absent when
    /// the register stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose_name: Option<String>,
    /// Source building structure code. `null` when the register stated nothing.
    pub structure_code: Option<String>,
    /// The register's name for `structure_code` (구조코드명) exactly as it wrote it. Absent when
    /// the register stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure_name: Option<String>,
    /// Official floor area (연면적) in square meters. `null` when the register wrote 0 or
    /// nothing.
    pub floor_area_m2: Option<f64>,
    /// Number of above-ground stories. `null` when the register stated nothing.
    pub stories: Option<i16>,
    /// Number of below-ground (basement) floors. `0` when none or unknown.
    pub below_ground_floors: i16,
    /// Whether the building has a rooftop (옥탑) structure counted as a floor.
    pub has_rooftop: bool,
    /// 옥탑 공용부 allocated area (㎡) reconciled from 전유공용면적. `null` when the
    /// building has no rooftop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rooftop_area_m2: Option<f64>,
    /// 옥탑 용도 (주용도 · 기타용도) reconciled from 전유공용면적. Empty when the
    /// building has no rooftop.
    pub rooftop_usage: String,
    /// Construction-approval year from the official source. `null` when the register states
    /// no plausible date — never fabricated.
    pub built_year: Option<i32>,
    /// The day its use was approved (사용승인일). Absent when the register wrote less than a whole
    /// day: one card in ten says the year alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_date: Option<NaiveDate>,
    /// Its height in meters. Absent when the register wrote 0 or nothing, or no height a building has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    /// Passenger elevators (승용승강기). Absent when the register wrote 0 or nothing: it writes 0 of
    /// buildings that have one too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passenger_elevator_count: Option<u32>,
    /// Emergency elevators (비상용승강기), absent as the passenger ones are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emergency_elevator_count: Option<u32>,
    /// 오수정화시설 the register states for a 공장, 창고 or 상가, the most persons first. Absent
    /// when it states none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sewage_facilities: Vec<BuildingPanelSewageFacility>,
    /// Current floor rows, including explicitly unresolved floor classifications.
    pub floors: Vec<BuildingPanelFloor>,
    /// Units whose register link resolves to this building.
    pub units: Vec<UnitResponse>,
}

/// One 오수정화시설 row of the register, `null` where it wrote 0 or nothing; at least one is stated.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BuildingPanelSewageFacility {
    /// The register's name of the method (형식코드명) exactly as it wrote it.
    pub method_name: Option<String>,
    /// How many persons the facility is sized for (인용).
    pub capacity_persons: Option<f64>,
    /// Its volume in cubic meters (루베).
    pub capacity_m3: Option<f64>,
}

/// A current floor-register row; unknown classifications remain visible.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BuildingPanelFloor {
    /// Stable Silver row identity.
    pub floor_row_id: String,
    /// Normalized Silver classification, including unknown or special floors.
    pub floor_kind: String,
    /// Number within the classified floor kind, absent when unresolved.
    pub floor_number: Option<u16>,
    /// Signed floor index from normalization, absent when unresolved.
    pub floor_index: Option<i32>,
    /// Normalized source display label, absent when unresolved.
    pub floor_display_ko: Option<String>,
}
