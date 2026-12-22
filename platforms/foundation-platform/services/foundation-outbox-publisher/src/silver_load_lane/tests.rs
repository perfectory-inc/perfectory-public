//! What a pass's commit records.

use std::collections::BTreeSet;

use super::{to_see, unrecorded, Held, HeldObject};

/// 2026-11-22, the first run of the industrial-complex load: the batch named every input, the profile workbook among
/// them, which the 2026-09-01 and 2026-10-01 loads had already recorded, and the commit refused the
/// whole batch ("a batch is appended whole or not at all"). The commit records only what the table
/// does not hold yet; with nothing new it records nothing.
#[test]
fn a_commit_records_only_the_objects_the_table_does_not_hold() {
    let profile =
        "bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-6.zip".to_owned();
    let list = "bronze/source=industrylandorkr__industrial_complex_list/operation=danjiList/scope=national/page-000001--sha256-aa.json".to_owned();
    let notice = "bronze/source=industrylandorkr__industrial_complex_notice/operation=danrefList/scope=national/page-000001--sha256-bb.json".to_owned();
    let planned = vec![profile.clone(), list.clone(), notice.clone()];
    let recorded: std::collections::BTreeSet<String> = [
        profile.clone(),
        format!("{profile}@development-stage-2099-01"),
    ]
    .into_iter()
    .collect();
    assert_eq!(unrecorded(&planned, &recorded), [list, notice]);
    let everything: std::collections::BTreeSet<String> = planned.iter().cloned().collect();
    assert!(unrecorded(&planned, &everything).is_empty());
}

/// What a run says a person must see: a held object by its own reason, though it also waited past its window, and one
/// that loaded late.
#[test]
fn a_run_names_what_it_held_what_it_saw_and_what_was_late() {
    let held = Held::from([(
        "bronze/source=datagokr__railway_station/a.csv".to_owned(),
        HeldObject {
            name: "railway_station".to_owned(),
            why: "185 rows shrank past the 215 rows before it".to_owned(),
        },
    )]);
    let seen = vec![(
        "link_rate_below_bound".to_owned(),
        "b.gz: loaded".to_owned(),
    )];
    let late = BTreeSet::from([
        "bronze/source=datagokr__railway_station/a.csv".to_owned(),
        "bronze/source=datagokr__port/c.csv".to_owned(),
    ]);
    let found = to_see(&held, seen, &late);
    assert_eq!(
        found.keys().collect::<Vec<_>>(),
        ["late", "link_rate_below_bound", "railway_station"]
    );
    assert_eq!(found["late"].len(), 1, "{found:?}");
    assert!(found["railway_station"][0].contains("not loaded: 185 rows shrank"));
    assert!(to_see(&Held::new(), Vec::new(), &BTreeSet::new()).is_empty());
}
