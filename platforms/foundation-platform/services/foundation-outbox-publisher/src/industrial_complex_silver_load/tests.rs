use chrono::{DateTime, Utc};
use serde_json::json;

use super::{complex_of, mirror_path, newest, planned_landings, INPUTS, PLAN_SCHEMA};
use crate::bronze_ledger_objects::LedgerObject;

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_default()
}

fn listed(key: &str, when: &str) -> LedgerObject {
    LedgerObject {
        source_slug: key
            .strip_prefix("bronze/source=")
            .and_then(|rest| rest.split_once('/'))
            .map(|(slug, _)| slug.to_owned())
            .unwrap_or_default(),
        key: key.to_owned(),
        landing: key.to_owned(),
        file: key.to_owned(),
        size_bytes: 1,
        collected_at: at(when),
        landed_at: at(when),
        former_keys: Vec::new(),
        provider_file_id: None,
        provider_updated_at: None,
        earlier_edition: false,
        edition_year: None,
    }
}

fn keys(chosen: &[&LedgerObject]) -> Vec<String> {
    chosen.iter().map(|object| object.key.clone()).collect()
}

/// The newest workbook, not the first: the profile prefix holds an old `.xlsx` and monthly zips.
#[test]
fn the_newest_object_of_the_inputs_extension_is_taken() -> anyhow::Result<()> {
    let profile = &INPUTS[0];
    let objects = [
        listed(
            "bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-1.xlsx",
            "2099-03-01T00:00:00Z",
        ),
        listed(
            "bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-6.zip",
            "2099-02-01T00:00:00Z",
        ),
        listed(
            "bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-7.zip",
            "2099-02-02T00:00:00Z",
        ),
    ];
    assert_eq!(
        keys(&newest(profile, &objects)?),
        ["bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-7.zip"]
    );
    assert!(
        newest(profile, &objects[..1]).is_err(),
        "no workbook: no export"
    );
    Ok(())
}

/// One detail per complex, the newest of each; no detail at all is a list that lacked none.
#[test]
fn the_newest_detail_of_each_complex_is_taken() -> anyhow::Result<()> {
    let detail = &INPUTS[3];
    assert!(detail.per_complex);
    let key = |code: &str, day: &str| {
        format!("bronze/source=industrylandorkr__industrial_complex_detail/operation=danjiDetInfo/complex={code}/ingest_date={day}/page-1.json")
    };
    let objects = [
        listed(&key("99999A", "2099-01-01"), "2099-01-01T00:00:00Z"),
        listed(&key("99999A", "2099-01-02"), "2099-01-02T00:00:00Z"),
        listed(&key("99999B", "2099-01-01"), "2099-01-01T00:00:00Z"),
    ];
    assert_eq!(
        keys(&newest(detail, &objects)?),
        [key("99999A", "2099-01-02"), key("99999B", "2099-01-01")]
    );
    assert!(newest(detail, &[])?.is_empty());
    assert_eq!(complex_of(&key("99999A", "2099-01-01")), Some("99999A"));
    assert_eq!(complex_of("bronze/source=x/complex=/a.json"), None);
    Ok(())
}

#[test]
fn a_fetched_object_lands_under_its_own_key_and_nowhere_else() -> anyhow::Result<()> {
    let root = std::path::Path::new("run");
    assert_eq!(
        mirror_path(
            root,
            "bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-6.zip"
        )?,
        root.join("bronze/source=vworldkr__industrial_complex_profile/20991231DS99999-6.zip")
    );
    for key in [
        "silver/x.zip",
        "bronze/source=a/../../etc/x.zip",
        "bronze/source=a//x.zip",
        "bronze/source=a/x y.zip",
    ] {
        assert!(mirror_path(root, key).is_err(), "{key}");
    }
    Ok(())
}

#[test]
fn a_plan_names_each_input_once() -> anyhow::Result<()> {
    let plan =
        |objects: serde_json::Value| json!({"schema_version": PLAN_SCHEMA, "objects": objects});
    assert_eq!(
        planned_landings(&plan(json!([{"landing": "b"}, {"landing": "a"}])))?,
        ["a", "b"]
    );
    assert!(planned_landings(&plan(json!([{"landing": "a"}, {"landing": "a"}]))).is_err());
    assert!(planned_landings(&plan(json!([]))).is_err());
    assert!(planned_landings(&json!({"schema_version": "other", "objects": []})).is_err());
    Ok(())
}
