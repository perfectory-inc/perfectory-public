//! What a pass's commit records.

use super::{fold_pass, unrecorded, LoadedButSeen};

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

/// W121g, 2026-12-08: the 실거래 catch-up's first pass with an export linked below the bound stopped the run and
/// left 4,720 objects owed. A pass that loaded and asks to be seen changed its table and lets the next pass go; the
/// run keeps what it says for its end. Any other error is the run's at once.
#[test]
fn a_pass_that_loaded_and_asks_to_be_seen_lets_the_next_pass_go() {
    let mut seen = Vec::new();
    assert!(!fold_pass(Ok(false), &mut seen).unwrap_or(true));
    let found = fold_pass(
        Err(LoadedButSeen("1 object(s) linked fewer unmasked lots".to_owned()).into()),
        &mut seen,
    );
    assert!(
        found.unwrap_or(false),
        "its objects are committed: it changed the table"
    );
    assert_eq!(seen, ["1 object(s) linked fewer unmasked lots"]);
    let other = fold_pass(
        Err(anyhow::anyhow!("the catalog did not answer")),
        &mut seen,
    );
    assert!(other.is_err(), "any other error stops the run");
    assert_eq!(seen.len(), 1);
}
