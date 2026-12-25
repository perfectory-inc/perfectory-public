//! The listing contract holds no person.

use std::error::Error;

use foundation_listing_api::fields::schema;
use serde_json::Value;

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
