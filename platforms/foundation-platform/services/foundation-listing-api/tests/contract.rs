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

/// The history table the contract names, which the service's catalog grant follows, is the one the list
/// reads (`lakehouse_domain::SILVER_LISTING_VERSION`).
#[test]
fn the_contracts_history_is_the_table_the_list_reads() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        schema()?["x-listing"]["history"],
        lakehouse_domain::SILVER_LISTING_VERSION.table_name.as_str()
    );
    Ok(())
}

/// A published direct listing goes back to review only for a change to what review checked (x-listing.review_again_on).
#[test]
fn an_edit_of_a_published_direct_listing_is_reviewed_again_only_for_what_review_checked(
) -> Result<(), Box<dyn Error>> {
    let lifecycle = Lifecycle::from_contract(&schema()?)?;
    let before = json!({
        "primary_pnu": "9999910100100010000", "place_id": "p", "sale_price_krw": 1,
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
