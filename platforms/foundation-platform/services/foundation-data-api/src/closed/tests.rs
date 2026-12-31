use anyhow::Result;
use serde_json::{json, Value};

use super::Closed;

const LAND: &str = "p_0001";
const OTHER: &str = "p_0002";

/// The list as the closing lane writes it, with these sections.
fn file(sections: &Value) -> Value {
    json!({
        "schema_version": 1, "revision": 7, "files": [], "lanes": [], "documents": {}, "case_documents": {},
        "sections": sections,
    })
}

fn read(file: &Value) -> Result<Closed> {
    Closed::read(&serde_json::to_vec(file)?)
}

#[test]
fn the_lane_writes_the_list_this_reads() -> Result<()> {
    assert_eq!(super::object_key()?, "serving/closed.json");
    Ok(())
}

#[test]
fn a_section_is_closed_whole_or_for_one_parcel() -> Result<()> {
    let nothing = read(&file(&json!({})))?;
    assert!(!nothing.holds("court_auction", LAND, 0));

    let whole = json!({ "court_auction": { "whole": true, "places": [], "cases": {} } });
    let whole = read(&file(&whole))?;
    assert!(whole.holds("court_auction", LAND, 7) && whole.holds("court_auction", OTHER, 7));
    assert!(!whole.holds("public_auction", LAND, 7));

    let one = json!({ "court_auction": { "whole": false, "places": [LAND], "cases": {} } });
    let one = read(&file(&one))?;
    assert!(one.holds("court_auction", LAND, 7));
    assert!(!one.holds("court_auction", OTHER, 7) && !one.holds("public_auction", LAND, 7));
    Ok(())
}

#[test]
fn a_closed_case_opens_with_files_that_left_it_out_and_closes_again_with_older_ones() -> Result<()>
{
    let case = json!({ "court_auction": { "whole": false, "places": [], "cases": { LAND: 5 } } });
    let case = read(&file(&case))?;

    for (left_out, holds) in [(0, true), (4, true), (5, false), (7, false), (4, true)] {
        assert_eq!(
            case.holds("court_auction", LAND, left_out),
            holds,
            "files that left out {left_out}"
        );
    }
    assert!(!case.holds("court_auction", OTHER, 0) && !case.holds("public_auction", LAND, 0));
    Ok(())
}

#[test]
fn a_list_that_may_close_more_than_it_says_is_refused() {
    let mut newer = file(&json!({}));
    newer["schema_version"] = json!(2);
    // Written before the lane told what it closes by section.
    let by_lane_alone = json!({
        "schema_version": 1, "revision": 7, "files": [], "lanes": ["parcel-court-auction"], "documents": {},
        "case_documents": {},
    });
    let half = file(&json!({ "court_auction": { "whole": false, "places": [] } }));
    for wrong in [newer, by_lane_alone, half, json!(null), json!([])] {
        assert!(read(&wrong).is_err(), "{wrong}");
    }
}
