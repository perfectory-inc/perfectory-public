//! Which roles open what. The documents publish them, and the console shows a menu by them. `Admin` opens every door.
//! A door that keeps no look says why; the changes made through it leave their own records.

use service_shell::Staff;

use crate::roles::{
    ADMIN, ALL, AUDIT_READER, DATA_READER, LANE_OPERATOR, LINEAGE_ADJUDICATOR, LINEAGE_STEWARD,
    MAP_EDITOR,
};

/// Why the routes of the data keep no look.
const NO_ONE_IN_IT: &str = "땅과 자료의 이야기이고 회원의 것이 없다";

/// What every one of staff reads: the industrial complexes, the flow of the data and each other's names.
pub(super) fn any_staff() -> Staff {
    Staff::any_of(ALL.map(|role| role.key)).unrecorded(NO_ONE_IN_IT)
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
    .unrecorded(NO_ONE_IN_IT)
}

/// Changing a polygon customers see.
pub(super) fn map_edit() -> Staff {
    Staff::any_of([ADMIN, MAP_EDITOR])
}

/// Deciding which older parcel or 법정동 a newer one is.
pub(super) fn lineage() -> Staff {
    Staff::any_of([ADMIN, LINEAGE_STEWARD, LINEAGE_ADJUDICATOR]).unrecorded(NO_ONE_IN_IT)
}

/// Ruling on such a decision when it needs a second person, never the one who made it.
pub(super) fn adjudicate() -> Staff {
    Staff::any_of([ADMIN, LINEAGE_ADJUDICATOR]).unrecorded(NO_ONE_IN_IT)
}

/// Running a lane once now.
pub(super) fn run_lane() -> Staff {
    Staff::any_of([ADMIN, LANE_OPERATOR])
        .unrecorded("작업을 돌린 것은 그 작업의 줄이 감사 기록에 남긴다")
}

/// Who changed what of the platform, when and why.
pub(super) fn audit() -> Staff {
    Staff::any_of([ADMIN, AUDIT_READER])
}

/// Who works here and what each may do.
pub(super) fn staff_accounts() -> Staff {
    Staff::any_of([ADMIN])
}
