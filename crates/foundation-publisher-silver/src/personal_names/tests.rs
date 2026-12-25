//! The mask is the Spark job's `mask_names`: `fixtures/names.tsv` is what it made of synthetic text.

use serde_json::json;

use super::{name_mask, NameMask, SOURCE_CONTRACT};

#[test]
fn the_mask_is_the_spark_jobs() -> anyhow::Result<()> {
    let mask = name_mask()?;
    let cases = include_str!("fixtures/names.tsv");
    let mut checked = 0;
    for line in cases.lines().filter(|line| !line.starts_with('#')) {
        let (text, expected) = line.split_once('\t').unwrap_or((line, ""));
        let (text, expected) = (text.replace("\\t", "\t"), expected.replace("\\t", "\t"));
        assert_eq!(mask.apply(&text)?, expected, "{text:?}");
        checked += 1;
    }
    assert_eq!(checked, 38);
    Ok(())
}

#[test]
fn rules_that_are_not_the_contracts_shape_or_mask_no_column_are_refused() -> anyhow::Result<()> {
    assert!(NameMask::new(&json!({"name_syllables": [2]})).is_err());
    let source: serde_json::Value = serde_json::from_str(SOURCE_CONTRACT)?;
    let rules = &source["personal_names"];
    assert!(NameMask::new(rules).is_ok());
    for columns in [
        json!(null),
        json!({"silver.court_auction_survey": "lease_text"}),
        json!({"silver.court_auction_survey": ["lease_txt"]}),
        json!({"silver.court_auction_survey": ["sent_date"]}),
        json!({"silver.court_auction_surveys": ["lease_text"]}),
    ] {
        let mut changed = rules.clone();
        changed["columns"] = columns;
        assert!(NameMask::new(&changed).is_err(), "{}", changed["columns"]);
    }
    Ok(())
}
