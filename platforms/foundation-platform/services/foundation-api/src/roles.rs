//! The roles of the platform's project, as the login server gives them (identity-platform
//! `config/member-applications.v1.json`; a test holds the two together).

/// A role a staff member may hold and what the console calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct StaffRole {
    /// The role, as the staff login names it.
    pub key: &'static str,
    /// What the console shows.
    pub display: &'static str,
}

const fn role(key: &'static str, display: &'static str) -> StaffRole {
    StaffRole { key, display }
}

/// Opens every door, and alone changes staff accounts.
pub const ADMIN: &str = "Admin";
/// Finds data and reads what it is like.
pub const DATA_READER: &str = "DataReader";
/// Changes the polygons customers see.
pub const MAP_EDITOR: &str = "MapEditor";
/// Decides which older parcel or 법정동 a newer one is.
pub const LINEAGE_STEWARD: &str = "LineageSteward";
/// Rules on such a decision as its second person.
pub const LINEAGE_ADJUDICATOR: &str = "LineageAdjudicator";
/// Runs a lane once.
pub const LANE_OPERATOR: &str = "LaneOperator";
/// Reads the audit record.
pub const AUDIT_READER: &str = "AuditReader";

/// Every role of the project.
pub const ALL: [StaffRole; 10] = [
    role(ADMIN, "관리자"),
    role("Operator", "운영"),
    role("BrokerVerifier", "사무소 확인"),
    role("DealAgent", "의뢰 담당"),
    role(DATA_READER, "데이터 보기"),
    role(MAP_EDITOR, "지도 고침"),
    role(LINEAGE_STEWARD, "계보 검토"),
    role(LINEAGE_ADJUDICATOR, "계보 승인"),
    role(LANE_OPERATOR, "레인 실행"),
    role(AUDIT_READER, "감사 보기"),
];
