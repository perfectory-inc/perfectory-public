//! The closed list of `dataset.yaml`. That a folder builds the rows of the stage it replaces is that
//! stage's test (`record_kind_stage/tests.rs`).

use super::DatasetStage;

const DEFINITION: &str =
    include_str!("../../../../../datasets/by-pnu/register-masters/dataset.yaml");

#[test]
fn a_definition_past_the_closed_list_is_refused() {
    let files = [("document.sql", "SELECT 1")];
    for (from, to) in [
        ("split: sido", "split: sigungu"),
        ("split: sido", "split: sido\nretries: 3"),
        ("key: [pnu]", "key: [mgmt_key]"),
        ("- mgmt_key", "- no_such_column"),
        ("silver.building_register_master", "silver.no_such_table"),
        ("registers:", "Registers; DROP:"),
        ("sql: document.sql", "sql: other.sql"),
    ] {
        assert!(DEFINITION.contains(from), "{from}");
        let changed = DEFINITION.replacen(from, to, 1);
        assert!(DatasetStage::of(&changed, &files).is_err(), "{to}");
    }
    assert!(DatasetStage::of(DEFINITION, &files).is_ok());
}
