//! The `silver_load_rows` check on a pass (root ADR-0631): the table's one commit must add the rows
//! its units staged.

use foundation_publisher_silver::silver_changes::ResultChecks;

use super::TableChecks;

const fn rows(rows: u64) -> ResultChecks {
    ResultChecks {
        rows,
        duplicate_keys: 0,
        missing_required: 0,
    }
}

/// A unit the table records already is counted but owes no row: its rows are at the head.
#[test]
fn a_pass_commit_that_adds_its_units_rows_names_none() {
    let mut checks = TableChecks::default();
    checks.staged("object-a", rows(2), true);
    checks.staged("object-b", rows(3), true);
    checks.staged("object-recorded", rows(4), false);
    checks.committed(5);
    assert!(checks.uncommitted.is_empty());
    assert_eq!((checks.objects, checks.rows), (3, 9));
}

/// One commit holds every unit of the pass, so a short commit names them all.
#[test]
fn a_pass_commit_short_of_its_units_rows_names_every_unit() {
    let mut checks = TableChecks::default();
    checks.staged("object-a", rows(2), true);
    checks.staged("object-b", rows(3), true);
    checks.committed(4);
    assert_eq!(checks.uncommitted, ["object-a", "object-b"]);
}
