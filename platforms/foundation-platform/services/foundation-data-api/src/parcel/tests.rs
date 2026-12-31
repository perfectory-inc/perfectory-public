use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use foundation_serving_files::shape::Fact;
use serde_json::{json, Value};

use super::{Around, Daily, Document};
use crate::closed::Closed;

const LAND: &str = "p_0001";
const PNU: &str = "9999910100200120003";

/// The lists' word on six sections: two of a source that tells of every parcel, one not read yet for this 시도, and one
/// whose files left out every case closed up to the fifth change.
fn facts() -> Result<BTreeMap<String, Fact>> {
    Ok(serde_json::from_value(json!({
        "land_register": {
            "every_parcel": true,
            "sources": [{ "name": "토지(임야)대장", "as_of": { "99": "2026-11-20" } }],
            "other_sources": [{ "name": "토지특성", "as_of": { "99": "2026-06" } }],
        },
        "land_use_plan": {
            "every_parcel": true,
            "sources": [{ "name": "토지이용계획", "as_of": { "99": "2026-11-18" } }],
        },
        "demolitions": {
            "sources": [
                { "name": "철거·멸실 신고", "as_of": { "99": "2026-10" } },
                { "name": "말소대장", "as_of": { "99": "2026-09" } },
            ],
        },
        "energy": { "sources": [{ "name": "건물에너지", "as_of": { "98": "2026-08" } }] },
        "deals": { "sources": [{ "name": "실거래가", "as_of": { "99": "2026-12-31" } }] },
        "court_auction": {
            "sources": [{ "name": "법원경매정보", "as_of": { "99": "2026-12-31" } }],
            "closed_revision": 5,
        },
    }))?)
}

fn nothing_closed() -> Result<Closed> {
    closed_cases(&json!({}))
}

/// Nothing closed but the court auctions these cases are of.
fn closed_cases(cases: &Value) -> Result<Closed> {
    let sections = json!({ "court_auction": { "whole": false, "places": [], "cases": cases } });
    let list = json!({ "schema_version": 1, "sections": sections });
    Closed::read(&serde_json::to_vec(&list)?)
}

fn around() -> Around<'static> {
    Around {
        region: Some("가상도 나상시 다상동"),
        complex: Some(("c1", "가상일반산업단지")),
        ..Around::default()
    }
}

/// A standing parcel's document with these sections.
fn standing(sections: &Value) -> String {
    json!({
        "place_id": LAND, "status": "standing", "pnu": PNU,
        "numbers": [
            { "pnu": PNU, "from": "2024-01-02", "until": null },
            { "pnu": "9999920100200120003", "from": null, "until": "2024-01-02" },
        ],
        "lon": 127.123, "lat": 36.123,
        "sections": sections,
    })
    .to_string()
}

fn answered(document: &str, daily: &str, closed: &Closed, around: &Around<'_>) -> Result<Value> {
    answered_with(&facts()?, document, daily, closed, around)
}

fn answered_with(
    facts: &BTreeMap<String, Fact>,
    document: &str,
    daily: &str,
    closed: &Closed,
    around: &Around<'_>,
) -> Result<Value> {
    let document: Document<'_> = serde_json::from_str(document)?;
    let daily: Daily<'_> = serde_json::from_str(daily)?;
    let facts = facts.iter().map(|(name, fact)| (name.as_str(), fact));
    let answer = document.answer(&daily, "99", &facts.collect(), closed, around)?;
    Ok(serde_json::to_value(&answer)?)
}

#[test]
fn a_parcel_says_where_it_is_and_what_each_source_says_of_it() -> Result<()> {
    let document =
        standing(&json!({ "land_register": { "land_category": "대", "area_m2": 330.5 } }));
    let daily = json!({ "sections": { "deals": { "total": 1 } } }).to_string();

    assert_eq!(
        answered(&document, &daily, &nothing_closed()?, &around())?,
        json!({
            "place_id": LAND, "status": "standing", "pnu": PNU, "legal_dong_code": "9999910100",
            "address": { "region": "가상도 나상시 다상동", "lot": "산 12-3" },
            "numbers": [
                { "pnu": PNU, "from": "2024-01-02", "until": null },
                { "pnu": "9999920100200120003", "from": null, "until": "2024-01-02" },
            ],
            "lon": 127.123, "lat": 36.123, "as_of_region": "99",
            "complex": { "complex_id": "c1", "name": "가상일반산업단지" },
            "sections": {
                "land_register": { "state": "given", "value": { "land_category": "대", "area_m2": 330.5 } },
                // Its source tells of every parcel, so one it says nothing of is not read yet.
                "land_use_plan": { "state": "not_yet" },
                "demolitions": { "state": "none" },
                "energy": { "state": "not_yet" },
                "deals": { "state": "given", "value": { "total": 1 } },
                "court_auction": { "state": "none" },
            },
        })
    );
    Ok(())
}

#[test]
fn an_answer_does_not_change_when_only_the_sources_dates_do() -> Result<()> {
    let document = standing(&json!({ "land_register": { "land_category": "대" } }));
    let read_again: BTreeMap<String, Fact> = serde_json::from_str(
        &serde_json::to_string(&facts()?)?
            .replace("2026-11", "2026-12")
            .replace("2026-12-31", "2027-01-01"),
    )?;
    assert_ne!(read_again, facts()?);

    assert_eq!(
        answered_with(&read_again, &document, "{}", &nothing_closed()?, &around())?,
        answered(&document, "{}", &nothing_closed()?, &around())?
    );
    Ok(())
}

#[test]
fn a_section_read_from_its_other_source_names_that_one() -> Result<()> {
    let mut document: Value = serde_json::from_str(&standing(&json!({ "land_register": {} })))?;
    document["other_source"] = json!(["land_register"]);
    let answer = answered(&document.to_string(), "{}", &nothing_closed()?, &around())?;

    assert_eq!(
        answer["sections"]["land_register"],
        json!({ "state": "given", "source": "토지특성", "value": {} })
    );
    Ok(())
}

#[test]
fn what_is_closed_is_withheld_whether_it_is_there_or_not() -> Result<()> {
    let daily = json!({ "sections": { "court_auction": { "cases": [] } } }).to_string();
    for (why, daily) in [("there", daily.as_str()), ("not there", "{}")] {
        for (closed_at, state) in [
            (6, "withheld"),
            (5, if why == "there" { "given" } else { "none" }),
        ] {
            let closed = closed_cases(&json!({ LAND: closed_at }))?;
            let answer = answered(&standing(&json!({})), daily, &closed, &around())?;
            let section = answer["sections"]["court_auction"]
                .as_object()
                .context("no section")?;

            assert_eq!(section["state"], state, "{why}, closed at {closed_at}");
            assert!(
                state != "withheld" || section.len() == 1,
                "a withheld one says nothing else"
            );
        }
    }
    Ok(())
}

#[test]
fn a_parcel_that_ended_says_where_it_was_and_no_section() -> Result<()> {
    let ended = json!({
        "place_id": LAND, "status": "ended", "pnu": PNU,
        "numbers": [{ "pnu": PNU, "from": null, "until": "2025-03-04" }],
        "lon": null, "lat": null, "now_at": "p_0002",
    });
    let answer = answered(
        &ended.to_string(),
        "{}",
        &nothing_closed()?,
        &Around::default(),
    )?;

    assert_eq!(
        answer,
        json!({
            "place_id": LAND, "status": "ended", "pnu": PNU, "legal_dong_code": "9999910100",
            "address": { "region": null, "lot": "산 12-3" },
            "numbers": [{ "pnu": PNU, "from": null, "until": "2025-03-04" }],
            "lon": null, "lat": null, "as_of_region": "99", "complex": null, "sections": {},
        })
    );
    Ok(())
}

#[test]
fn a_parcel_answered_for_one_that_ended_says_so() -> Result<()> {
    let ended = json!({
        "place_id": "p_0009", "status": "ended", "pnu": "9999910100200120001",
        "numbers": [
            { "pnu": "9999910100200120001", "from": "2024-01-02", "until": "2025-03-04" },
            { "pnu": "9999920100200120001", "from": null, "until": "2024-01-02" },
        ],
        "lon": null, "lat": null, "now_at": LAND,
    })
    .to_string();
    let ended: Document<'_> = serde_json::from_str(&ended)?;
    let around = Around {
        instead_of: Some(&ended),
        ..around()
    };
    let answer = answered(&standing(&json!({})), "{}", &nothing_closed()?, &around)?;

    assert_eq!(answer["place_id"], LAND);
    assert_eq!(
        answer["instead_of"],
        json!({ "place_id": "p_0009", "pnu": "9999910100200120001", "until": "2025-03-04" })
    );
    Ok(())
}
