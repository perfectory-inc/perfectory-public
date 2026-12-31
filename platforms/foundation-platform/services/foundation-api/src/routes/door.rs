//! Which roles open what. The documents publish them, and the console shows a menu by them. `Admin` opens every door.

use service_shell::Staff;

use crate::roles::{
    ADMIN, ALL, AUDIT_READER, DATA_READER, LANE_OPERATOR, LINEAGE_ADJUDICATOR, LINEAGE_STEWARD,
    MAP_EDITOR,
};

/// What every one of staff reads: the industrial complexes, the flow of the data and each other's names.
pub(super) fn any_staff() -> Staff {
    Staff::any_of(ALL.map(|role| role.key))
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

/// Who works here and what each may do.
pub(super) fn staff_accounts() -> Staff {
    Staff::any_of([ADMIN])
}
