//! The listing contract: its columns are the store's, it holds no person, and it
//! checks a write.

use std::error::Error;

use foundation_listing_api::{schema, write::Lifecycle, Contract, COLUMNS};
use serde_json::{json, Value};

/// Every property name in `value`, at any depth (the root's, the assets', the options').
fn property_names(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(properties)) = map.get("properties") {
                names.extend(properties.keys().cloned());
            }
            map.values().for_each(|child| property_names(child, names));
        }
        Value::Array(items) => items.iter().for_each(|child| property_names(child, names)),
        _ => {}
    }
}

#[test]
fn the_contracts_column_properties_are_the_stores_columns() -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let mut columns: Vec<&str> = schema["properties"]
        .as_object()
        .ok_or("the contract has no properties")?
        .iter()
        .filter(|(_, property)| property["x-listing"]["store"] == "column")
        .map(|(name, _)| name.as_str())
        .collect();
    columns.sort_unstable();
    let mut store = COLUMNS.to_vec();
    store.sort_unstable();
    assert_eq!(columns, store);
    Ok(())
}

#[test]
fn no_property_holds_a_person() -> Result<(), Box<dyn Error>> {
    // Names and phones live in the members-and-customers domain.
    const PERSON: [&str; 11] = [
        "phone",
        "tel",
        "mobile",
        "email",
        "contact",
        "seller",
        "representative",
        "nickname",
        "person",
        "author",
        "manager",
    ];
    let mut names = Vec::new();
    property_names(&schema()?, &mut names);
    assert!(
        names.len() > 50,
        "the walk found {} properties",
        names.len()
    );
    let people: Vec<&String> = names
        .iter()
        .filter(|name| name.split('_').any(|word| PERSON.contains(&word)))
        .collect();
    assert!(
        people.is_empty(),
        "properties that hold a person: {people:?}"
    );
    Ok(())
}

fn listing() -> Value {
    json!({
        "listing_id": "019e244b-3bcb-72f3-9b1e-d7ee187fed7f",
        "status": "published",
        "version": 1,
        "published_at": "2026-05-14T02:22:50.891518Z",
        "updated_at": "2026-05-14T05:27:44.568777Z",
        "primary_pnu": "9999910100100010000",
        "place_id": null,
        "asset_type": "land",
        "transaction_method": "direct",
        "deal_type": "sale",
        "visibility": "public",
        "sale_price_krw": 1_000_000_000,
        "assets": [{ "asset_type": "land", "is_primary": true, "order_number": 1, "pnu": "9999910100100010000" }]
    })
}

#[test]
fn the_contract_takes_a_listing_and_refuses_a_person_a_bad_id_or_a_lease_without_rent(
) -> Result<(), Box<dyn Error>> {
    let contract = Contract::load()?;
    assert_eq!(contract.violations(&listing()), Vec::<String>::new());
    let mut with_phone = listing();
    with_phone["contact_phone"] = json!("010-0000-0000");
    assert_eq!(contract.violations(&with_phone).len(), 1);
    let mut bad_id = listing();
    bad_id["listing_id"] = json!("not-a-uuid");
    assert_eq!(contract.violations(&bad_id).len(), 1);
    let mut lease_without_rent = listing();
    lease_without_rent["deal_type"] = json!("lease");
    assert!(!contract.violations(&lease_without_rent).is_empty());
    let mut unsaid = listing();
    unsaid
        .as_object_mut()
        .ok_or("not an object")?
        .remove("visibility");
    assert_eq!(
        contract.violations(&unsaid).len(),
        1,
        "a listing says who sees it"
    );
    Ok(())
}

/// A unit is named by its id, and only a building has a part, whose floors, area or number is said.
#[test]
fn an_asset_says_only_what_its_kind_can() -> Result<(), Box<dyn Error>> {
    let contract = Contract::load()?;
    let taken = |asset_type: &str, field: &str, said: Value| {
        let mut offered = listing();
        offered["assets"][0]["asset_type"] = json!(asset_type);
        offered["assets"][0][field] = said;
        contract.violations(&offered).is_empty()
    };
    let unit = json!("00000000-0000-8000-8000-000000000711");
    assert!(taken("unit", "unit_id", unit.clone()));
    assert!(!taken("building", "unit_id", unit));
    let floors = json!([{ "floor_kind": "basement", "floor_number": 1 }, { "floor_kind": "above_ground", "floor_number": 1 }]);
    let part = json!({ "floors": floors, "area_m2": 84.5, "unit_name": "203" });
    assert!(taken("building", "part", part.clone()));
    assert!(!taken("building", "part", json!({})));
    assert!(taken("building", "part", json!({ "unit_name": "203" })));
    assert!(!taken("building", "part", json!({ "floors": [] })));
    let twice = json!([floors[0], floors[0]]);
    assert!(!taken("building", "part", json!({ "floors": twice })));
    assert!(!taken("unit", "part", part));
    assert!(!taken("building", "part", json!({ "area_m2": 0 })));
    Ok(())
}

/// What a listing offers fits its deal and its category, and all of it names no unit and no part.
#[test]
fn what_is_offered_fits_the_deal_the_category_and_the_assets() -> Result<(), Box<dyn Error>> {
    let contract = Contract::load()?;
    let taken = |changes: Value| {
        let mut offered = listing();
        for (field, value) in changes.as_object().into_iter().flatten() {
            offered[field] = value.clone();
        }
        contract.violations(&offered).is_empty()
    };
    let unit = json!([{ "asset_type": "unit", "is_primary": true, "order_number": 0, "unit_id": "00000000-0000-8000-8000-000000000711" }]);
    let lease = |scope: &str| json!({ "deal_type": "lease", "deposit_krw": 1, "monthly_rent_krw": 1, "scope": scope });
    assert!(taken(json!({})), "an imported listing was never asked");
    assert!(taken(json!({ "scope": "building_only" })));
    assert!(!taken(json!({ "scope": "land" })));
    assert!(taken(lease("all")));
    assert!(!taken(lease("building_only")));
    assert!(taken(json!({ "category": "land", "scope": "all" })));
    assert!(!taken(json!({ "category": "land", "scope": "part" })));
    assert!(taken(json!({ "assets": unit, "scope": "part" })));
    assert!(!taken(json!({ "assets": unit, "scope": "all" })));
    // A parcel under the buildings is left out only where the land goes with them.
    let kept = |scope: &str| json!({ "scope": scope, "excluded_place_ids": ["p_2"] });
    assert!(taken(kept("all")));
    assert!(!taken(kept("building_only")));
    assert!(!taken(kept("part")));
    assert!(!taken(
        json!({ "category": "land", "excluded_place_ids": ["p_2"] })
    ));
    assert!(!taken(json!({ "excluded_place_ids": [] })));
    Ok(())
}

/// A published direct listing goes back to review only for a change to what review checked (x-listing.review_again_on).
#[test]
fn an_edit_of_a_published_direct_listing_is_reviewed_again_only_for_what_review_checked(
) -> Result<(), Box<dyn Error>> {
    let lifecycle = Lifecycle::from_contract(&schema()?)?;
    let before = json!({
        "primary_pnu": "9999910100100010000", "place_id": "p", "sale_price_krw": 1, "scope": "all",
        "assets": [{ "pnu": "9999910100100010000" }, { "pnu": "9999910100100020000", "building_register_key": "k" }]
    });
    let changed = |path: &[&str], to: Value| {
        let mut after = before.clone();
        let mut at = &mut after;
        for key in path {
            at = match key.parse::<usize>() {
                Ok(index) => &mut at[index],
                Err(_) => &mut at[*key],
            };
        }
        *at = to;
        lifecycle.reviews_again(&before, &after)
    };
    assert!(
        !changed(&["sale_price_krw"], json!(2)),
        "a price is no ownership"
    );
    assert!(!changed(&["description"], json!("새 설명")));
    let mut reordered = before.clone();
    reordered["assets"] = json!([before["assets"][1], before["assets"][0]]);
    assert!(
        !lifecycle.reviews_again(&before, &reordered),
        "the same assets in another order"
    );
    assert!(changed(&["primary_pnu"], json!("9999910100100030000")));
    assert!(changed(&["place_id"], Value::Null));
    assert!(changed(
        &["assets", "1", "building_register_key"],
        json!("k2")
    ));
    assert!(changed(
        &["assets", "0", "pnu"],
        json!("9999910100100030000")
    ));
    assert!(changed(&["scope"], json!("building_only")));
    assert!(changed(&["excluded_place_ids"], json!(["p_2"])));
    assert!(changed(
        &["assets", "0", "unit_id"],
        json!("00000000-0000-8000-8000-000000000711")
    ));
    assert!(changed(
        &["assets", "1", "part"],
        json!({ "area_m2": 84.0 })
    ));
    let to = |method, changes| {
        lifecycle
            .find_changing("edit", Some("published"), method, changes)
            .map(|t| t.to.as_str())
    };
    assert_eq!(to("direct", false), Some("published"));
    assert_eq!(to("direct", true), Some("in_review"));
    assert_eq!(
        to("brokerage", true),
        Some("published"),
        "an office's listing has no review"
    );
    assert_eq!(
        lifecycle
            .find("edit", Some("published"), "direct")
            .map(|t| t.to.as_str()),
        Some("published")
    );
    Ok(())
}

/// A listing imported from before the question answers it without a review; anything more than the answer is reviewed.
#[test]
fn the_first_answer_to_what_is_offered_is_not_reviewed_again() -> Result<(), Box<dyn Error>> {
    const HERE: &str = "9999910100100010000";
    let lifecycle = Lifecycle::from_contract(&schema()?)?;
    let offers = |scope: Value, assets: Value| json!({ "primary_pnu": HERE, "place_id": "p", "scope": scope, "assets": assets });
    let building =
        |key: &str| json!({ "asset_type": "building", "pnu": HERE, "building_register_key": key });
    let land = |pnu: &str| json!({ "asset_type": "land", "pnu": pnu, "place_id": "p" });
    let unit = |id: Value| json!({ "asset_type": "unit", "pnu": HERE, "building_register_key": "k", "unit_id": id });
    let blank = offers(Value::Null, json!([building("k"), land(HERE)]));
    let reviewed = |before: &Value, after: &Value| lifecycle.reviews_again(before, after);

    for (scope, assets) in [
        ("all", blank["assets"].clone()),
        ("all", json!([building("k"), building("k2")])),
        ("building_only", json!([building("k")])),
        ("part", json!([unit(json!("u"))])),
    ] {
        assert!(!reviewed(&blank, &offers(json!(scope), assets)), "{scope}");
    }
    let mut never_there = blank.clone();
    never_there
        .as_object_mut()
        .ok_or("no object")?
        .remove("scope");
    assert!(!reviewed(
        &never_there,
        &offers(json!("all"), json!([building("k")]))
    ));

    let moved = offers(
        json!("all"),
        json!([building("k"), land("9999910100100020000")]),
    );
    assert!(reviewed(&blank, &moved), "another parcel with the answer");
    let still_blank = offers(Value::Null, json!([building("k2"), land(HERE)]));
    assert!(reviewed(&blank, &still_blank), "a change without an answer");
    let answered = offers(json!("building_only"), json!([building("k")]));
    assert!(
        reviewed(&answered, &offers(json!("all"), json!([building("k")]))),
        "a second answer"
    );

    let room = offers(Value::Null, json!([unit(Value::Null)]));
    assert!(!reviewed(
        &room,
        &offers(json!("part"), json!([unit(json!("u"))]))
    ));
    assert!(
        reviewed(&room, &offers(json!("all"), json!([building("k")]))),
        "a room is not the building"
    );
    let named = offers(Value::Null, json!([unit(json!("u"))]));
    assert!(
        reviewed(&named, &offers(json!("part"), json!([unit(json!("u2"))]))),
        "another room"
    );
    Ok(())
}
