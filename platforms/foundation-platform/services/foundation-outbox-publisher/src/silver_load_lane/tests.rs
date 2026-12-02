//! What a pass's commit records.

use super::unrecorded;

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
