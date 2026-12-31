//! Which roles of the platform's project (identity-platform `config/member-applications.v1.json`) open what. The
//! documents publish them, and the console shows a menu by them. `Admin` opens every door.

use service_shell::Staff;

const ADMIN: &str = "Admin";
const DATA_READER: &str = "DataReader";
const MAP_EDITOR: &str = "MapEditor";
const LINEAGE_STEWARD: &str = "LineageSteward";
const LINEAGE_ADJUDICATOR: &str = "LineageAdjudicator";
const LANE_OPERATOR: &str = "LaneOperator";
const AUDIT_READER: &str = "AuditReader";

/// Every role of the project.
pub(super) const ROLES: [&str; 10] = [
    ADMIN,
    "Operator",
    "BrokerVerifier",
    "DealAgent",
    DATA_READER,
    MAP_EDITOR,
    LINEAGE_STEWARD,
    LINEAGE_ADJUDICATOR,
    LANE_OPERATOR,
    AUDIT_READER,
];

/// What every one of staff reads: the industrial complexes and the flow of the data.
pub(super) fn any_staff() -> Staff {
    Staff::any_of(ROLES)
}

/// The data catalog: whoever works on data finds it there.
pub(super) fn data() -> Staff {
    Staff::any_of([
        ADMIN,
        DATA_READER,
        MAP_EDITOR,
        LINEAGE_STEWARD,
        LINEAGE_ADJUDICATOR,
        LANE_OPERATOR,
    ])
}

/// Changing a polygon customers see.
pub(super) fn map_edit() -> Staff {
    Staff::any_of([ADMIN, MAP_EDITOR])
}

/// Deciding which older parcel or 법정동 a newer one is.
pub(super) fn lineage() -> Staff {
    Staff::any_of([ADMIN, LINEAGE_STEWARD, LINEAGE_ADJUDICATOR])
}

/// Ruling on such a decision when it needs a second person, never the one who made it.
pub(super) fn adjudicate() -> Staff {
    Staff::any_of([ADMIN, LINEAGE_ADJUDICATOR])
}

/// Running a lane once now.
pub(super) fn run_lane() -> Staff {
    Staff::any_of([ADMIN, LANE_OPERATOR])
}

/// Who changed what of the platform, when and why.
pub(super) fn audit() -> Staff {
    Staff::any_of([ADMIN, AUDIT_READER])
}
