//! The rule an edition passes to be accepted, as `vworld_parcel_editions.py` states it, and the
//! accepted entries laid after the contract's editions. Synthetic 시도 99 and 98 only.

use anyhow::Context as _;
use chrono::NaiveDate;
use serde_json::{json, Value};

use super::{
    accepted_object, accepted_prefix, bracketing, cadastral_sido, check_not_partial,
    held_reuploads, load_objects, names, propose, provider_edition, snapshot_id, valid_from_utc,
    validate, with_accepted, Measured, ACCEPTED_SCHEMA, CONTRACT_JSON,
};

fn object(edition: &str, region: &str) -> Value {
    json!({
        "object_key": format!("bronze/source=vworldkr__parcel/synthetic-{edition}-{region}.zip"),
        "bytes": 1000,
        "dataset_name": format!("LSMD_CONT_LDREG_{region}_{edition}"),
        "region_code": region,
        "granularity": if region.len() == 2 { "sido" } else { "sigungu" },
    })
}

/// An edition entry over the 시도 `sido` and the 시군구 `districts`.
fn entry(edition: &str, sido: &[&str], districts: &[String]) -> Value {
    let objects = sido
        .iter()
        .map(|region| object(edition, region))
        .chain(districts.iter().map(|region| object(edition, region)))
        .collect::<Vec<_>>();
    json!({
        "provider_base_month": format!("{}-{}", &edition[..4], &edition[4..]),
        "extracted_on": {"earliest": "2099-01-05", "latest": "2099-01-07"},
        "handoff_prefix": format!("work/synthetic/edition={edition}"),
        "granularity_counts": {"sido": sido.len(), "sigungu": districts.len()},
        "objects": objects,
    })
}

/// Twenty 시군구 of 시도 99 (and `extra` of 98).
fn districts(extra: usize) -> Vec<String> {
    (1..=20)
        .map(|number| format!("99{number:03}"))
        .chain((1..=extra).map(|number| format!("98{number:03}")))
        .collect()
}

fn contract() -> Value {
    json!({
        "schema_version": 2,
        "load_granularity": "sigungu",
        "snapshot_id_prefix": "vworldkr__parcel-",
        "handoff_suffix": ".jsonl.gz",
        "new_edition_bounds": {"max_sido_set_difference": 3, "max_sigungu_count_change_share": 0.05},
        "accepted_editions": {"prefix": "control/parcel-editions/accepted/"},
        "editions": {
            "209901": entry("209901", &["99"], &districts(0)),
            "209902": entry("209902", &["99"], &districts(0)),
        },
    })
}

fn accepted(edition: &str, at: &str, body: &Value) -> Value {
    json!({"schema_version": ACCEPTED_SCHEMA, "edition": edition, "accepted_at_utc": at, "entry": body})
}

#[test]
fn the_embedded_contract_passes_its_own_rule() -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    validate(&contract)?;
    let held = names(&contract)?;
    let mut sorted = held.clone();
    sorted.sort();
    assert_eq!(held, sorted);
    assert_eq!(
        accepted_prefix(&contract)?,
        "control/parcel-editions/accepted/"
    );
    Ok(())
}

#[test]
fn an_accepted_edition_is_laid_after_the_contract_s_and_never_over_one() -> anyhow::Result<()> {
    let base = contract();
    let new = entry("209903", &["99"], &districts(0));
    let merged = with_accepted(&base, &[accepted("209903", "2099-03-02T00:00:00Z", &new)])?;
    assert_eq!(names(&merged)?, ["209901", "209902", "209903"]);
    // An edition the contract holds stays the contract's.
    let other = entry("209902", &["99"], &districts(1));
    let kept = with_accepted(&base, &[accepted("209902", "2099-03-02T00:00:00Z", &other)])?;
    assert_eq!(kept["editions"]["209902"], base["editions"]["209902"]);
    // A re-upload accepted later replaces the earlier acceptance of the same edition.
    let mut again = new.clone();
    again["extracted_on"]["latest"] = json!("2099-03-09");
    let merged = with_accepted(
        &base,
        &[
            accepted("209903", "2099-03-10T00:00:00Z", &again),
            accepted("209903", "2099-03-02T00:00:00Z", &new),
        ],
    )?;
    assert_eq!(
        merged["editions"]["209903"]["extracted_on"]["latest"],
        "2099-03-09"
    );
    // Another schema is refused, and so is an accepted entry that breaks the contract's rule.
    let mut wrong = accepted("209903", "2099-03-02T00:00:00Z", &new);
    wrong["schema_version"] = json!("v0");
    assert!(with_accepted(&base, &[wrong]).is_err());
    let mut broken = new;
    broken["granularity_counts"]["sigungu"] = json!(3);
    assert!(with_accepted(
        &base,
        &[accepted("209903", "2099-03-02T00:00:00Z", &broken)]
    )
    .is_err());
    Ok(())
}

#[test]
fn the_accepted_key_names_the_upload_not_the_day() -> anyhow::Result<()> {
    let body = entry("209903", &["99"], &districts(0));
    let prefix = "control/parcel-editions/accepted/";
    let (key, object) = accepted_object(prefix, "209903", &body, "2099-03-02T00:00:00Z")?;
    let leaf = key
        .strip_prefix("control/parcel-editions/accepted/209903/")
        .context("the edition's prefix")?;
    assert_eq!(leaf.strip_suffix(".json").map(str::len), Some(64), "{key}");
    assert_eq!(object["schema_version"], ACCEPTED_SCHEMA);
    let (later, _) = accepted_object(prefix, "209903", &body, "2099-03-05T00:00:00Z")?;
    assert_eq!(key, later, "the same upload is the same object");
    let mut reuploaded = body;
    reuploaded["objects"][0]["bytes"] = json!(7);
    let (other, _) = accepted_object(prefix, "209903", &reuploaded, "2099-03-05T00:00:00Z")?;
    assert_ne!(key, other);
    Ok(())
}

#[test]
fn the_provider_s_edition_is_its_newest_month_and_never_an_older_one() -> anyhow::Result<()> {
    let base = contract();
    assert_eq!(
        provider_edition(&base, ["2099-02", "2099-03", ""])?,
        ("209903".to_owned(), false)
    );
    assert_eq!(
        provider_edition(&base, ["2099-02"])?,
        ("209902".to_owned(), true)
    );
    assert!(provider_edition(&base, ["2099-01"]).is_err());
    assert!(provider_edition(&base, []).is_err());
    Ok(())
}

#[test]
fn a_held_edition_s_files_updated_after_its_extraction_are_named() -> anyhow::Result<()> {
    let day = |day| chrono::NaiveDate::from_ymd_opt(2099, 1, day).context("a day");
    assert_eq!(
        held_reuploads(
            &contract(),
            [("held.zip", day(7)?), ("later.zip", day(9)?)],
            "209902"
        )?,
        ["later.zip 2099-01-09"]
    );
    Ok(())
}

#[test]
fn a_partial_listing_is_not_a_new_edition() -> anyhow::Result<()> {
    let base = contract();
    let objects = |entry: Value| entry["objects"].as_array().cloned().unwrap_or_default();
    // A merger: 시도 99 leaves while 98 appears.
    let merged = (1..=20)
        .map(|number| format!("98{number:03}"))
        .collect::<Vec<_>>();
    check_not_partial(&base, "209903", &objects(entry("209903", &[], &merged)))?;
    // Half a country, or one 시도 gone with none appearing, is refused.
    let half = (1..=10)
        .map(|number| format!("99{number:03}"))
        .collect::<Vec<_>>();
    assert!(check_not_partial(&base, "209903", &objects(entry("209903", &[], &half))).is_err());
    assert!(check_not_partial(&base, "209903", &objects(entry("209903", &[], &[]))).is_err());
    // One more 시군구 of twenty is within the 5 % bound; two are not.
    check_not_partial(
        &base,
        "209903",
        &objects(entry("209903", &[], &districts(1))),
    )?;
    assert!(check_not_partial(
        &base,
        "209903",
        &objects(entry("209903", &[], &districts(2)))
    )
    .is_err());
    Ok(())
}

fn measured(edition: &str, region: &str, members: &[&str]) -> Measured {
    Measured {
        object_key: format!("bronze/source=vworldkr__parcel/new-{region}.zip"),
        bytes: 42,
        members: members.iter().map(|member| (*member).to_owned()).collect(),
        member_dates: vec![format!("2099-0{}-0{}", &edition[5..6], region.len())],
    }
}

#[test]
fn a_proposal_is_the_measured_shapefiles_checked_by_the_rule() -> anyhow::Result<()> {
    let base = contract();
    let on = NaiveDate::from_ymd_opt(2099, 3, 6).context("day")?;
    let mut rows = vec![measured(
        "209903",
        "99",
        &[
            "LSMD_CONT_LDREG_99_209903.shp",
            "LSMD_CONT_LDREG_99_209903.dbf",
        ],
    )];
    for district in districts(0) {
        let shape = format!("LSMD_CONT_LDREG_{district}_209903.shp");
        rows.push(measured("209903", &district, &[shape.as_str()]));
    }
    let entry = propose(&base, "209903", &rows, on)?;
    assert_eq!(entry["provider_base_month"], "2099-03");
    assert_eq!(
        entry["granularity_counts"],
        json!({"sido": 1, "sigungu": 20})
    );
    assert_eq!(
        entry["objects"][0]["granularity"], "sido",
        "provinces first"
    );
    assert_eq!(entry["objects"][1]["region_code"], "99001");
    assert_eq!(entry["handoff_prefix"], "work/synthetic/edition=209903");
    assert_eq!(entry["measured_at_utc"], "2099-03-06");
    assert_eq!(
        entry["extracted_on"],
        json!({"earliest": "2099-03-02", "latest": "2099-03-05"})
    );

    // A ZIP of two shapefiles, or of another edition's, is no member of this edition.
    let mut two = rows.clone();
    two[1]
        .members
        .push("LSMD_CONT_LDREG_99002_209903.shp".to_owned());
    assert!(propose(&base, "209903", &two, on).is_err());
    let mut other = rows.clone();
    other[1].members = vec!["LSMD_CONT_LDREG_99001_209902.shp".to_owned()];
    assert!(propose(&base, "209903", &other, on).is_err());
    // Half the districts is a partial collection.
    assert!(propose(&base, "209903", &rows[..11], on).is_err());
    Ok(())
}

/// The load's lineage and objects are the Python reader's (`snapshot_id`, `valid_from_utc`,
/// `load_objects`): the contract's prefix and name, the first of the month, the load granularity.
#[test]
fn an_editions_lineage_and_objects_are_the_python_readers() -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    let name = names(&contract)?.last().cloned().context("an edition")?;
    assert_eq!(
        snapshot_id(&contract, &name)?,
        format!("vworldkr__parcel-{name}")
    );
    assert!(snapshot_id(&contract, "209912").is_err());
    assert_eq!(
        valid_from_utc("209902")?.to_rfc3339(),
        "2099-02-01T00:00:00+00:00"
    );
    assert!(valid_from_utc("209913").is_err());
    let objects = load_objects(&contract, &name)?;
    assert!(!objects.is_empty());
    assert!(objects
        .iter()
        .all(|object| object["granularity"] == contract["load_granularity"]));
    Ok(())
}

#[test]
fn the_editions_that_bracket_a_change_are_extracted_wholly_before_and_wholly_after_it(
) -> anyhow::Result<()> {
    let extracted = |earliest: &str, latest: &str| json!({"extracted_on": {"earliest": earliest, "latest": latest}});
    let contract = json!({"editions": {
        "209901": extracted("2099-01-05", "2099-01-07"),
        "209903": extracted("2099-03-08", "2099-03-09"),
        "209905": extracted("2099-05-01", "2099-05-02"),
    }});
    let both = |before: &str, after: &str| (Some(before.to_owned()), Some(after.to_owned()));
    assert_eq!(bracketing(&contract, "20990301")?, both("209901", "209903"));
    // Extracted on the day itself, the edition is neither side.
    assert_eq!(
        bracketing(&contract, "2099-03-08")?,
        both("209901", "209905")
    );
    assert_eq!(
        bracketing(&contract, "2099-06-01")?,
        (Some("209905".to_owned()), None)
    );
    assert_eq!(
        bracketing(&contract, "2098-12-31")?,
        (None, Some("209901".to_owned()))
    );
    assert!(bracketing(&contract, "2099-13-01").is_err());
    Ok(())
}

#[test]
fn the_cadastral_sido_are_the_first_editions_sido_objects() -> anyhow::Result<()> {
    let objects = |codes: &[&str]| {
        codes
            .iter()
            .map(|code| json!({"region_code": code, "granularity": if code.len() == 2 { "sido" } else { "sigungu" }}))
            .collect::<Vec<_>>()
    };
    let contract = json!({"editions": {
        "209906": {"objects": objects(&["99", "98", "99110", "97110"])},
        "209910": {"objects": objects(&["96"])}}});
    assert_eq!(cadastral_sido(&contract)?, ["98", "99"]);
    Ok(())
}
