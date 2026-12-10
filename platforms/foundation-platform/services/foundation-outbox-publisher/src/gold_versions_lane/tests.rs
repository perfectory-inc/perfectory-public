use serde_json::json;

use super::{is_versions_build, outcome_word, summary_line, with_findings};

#[test]
fn only_a_build_of_versions_is_a_lane_build() {
    assert!(is_versions_build("build-parcel-energy-versions"));
    assert!(is_versions_build("build-complex-catalog-versions"));
    assert!(!is_versions_build("build--versions"));
    assert!(!is_versions_build("rebuild-parcel-energy"));
    assert!(!is_versions_build("run-gold-versions"));
}

#[test]
fn a_commit_changed_the_table_and_nothing_to_do_did_not() -> anyhow::Result<()> {
    assert_eq!(outcome_word(&json!({"outcome": "committed"}))?, "changed");
    assert_eq!(outcome_word(&json!({"outcome": "unchanged"}))?, "unchanged");
    // A rehearsal writes nothing: no lane runs one, and its word is refused.
    assert!(outcome_word(&json!({"outcome": "rehearsed"})).is_err());
    assert!(outcome_word(&json!({})).is_err());
    Ok(())
}

#[test]
fn the_line_carries_the_host_journal_fields() {
    let committed = json!({
        "outcome": "committed", "version_seq": 7,
        "diff": {"added": 2, "changed": 3, "removed": 1},
    });
    assert_eq!(
        summary_line(&committed),
        "outcome=committed version_seq=7 keys_changed=6"
    );
    assert_eq!(
        summary_line(&json!({"outcome": "unchanged"})),
        "outcome=unchanged version_seq=- keys_changed=0"
    );
}

#[test]
fn the_line_names_the_held_sidos() {
    let partial = json!({
        "outcome": "committed", "version_seq": 9,
        "diff": {"added": 1, "changed": 0, "removed": 0},
        "held": [{"sido": "97", "why": "a refusal"}, {"sido": "98", "why": "another"}],
    });
    assert_eq!(
        summary_line(&partial),
        "outcome=committed version_seq=9 keys_changed=1 held=97,98"
    );
}

#[test]
fn the_lost_base_pins_are_the_lane_s_findings_and_none_is_reported_as_none() {
    let lost = with_findings(json!({
        "outcome": "committed", "lost_base_pins": {"silver.land": 796}
    }));
    assert_eq!(
        lost["findings"],
        json!({"lost_base_pins": {"silver.land": 796}})
    );
    // A build that reads no base side (a whole table, place_link) reports that it lost none.
    let none = with_findings(json!({"outcome": "unchanged"}));
    assert_eq!(none["findings"], json!({"lost_base_pins": {}}));
    assert_eq!(none["outcome"], "unchanged");
}
