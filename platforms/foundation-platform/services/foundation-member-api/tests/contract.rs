//! The member contract: every property says whether it is personal, only a
//! `Contact`, a customer's mail and the request bodies hold personal values, and a contact's properties are the columns
//! it is read from.

use std::error::Error;

use foundation_member_api::{schema, Queries, CONTACT_COLUMNS, SEALED_COLUMNS};
use serde_json::Value;

/// The resources that hold a person's values: a contact, and a mail to the inquiry address.
const PERSONAL: [&str; 3] = ["Contact", "StaffInquiryHead", "StaffInquiry"];
const MARKS: [&str; 4] = ["none", "contact", "identity", "sensitive"];

#[test]
fn every_property_is_marked_and_only_a_contact_or_a_mail_holds_a_person(
) -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let resources = schema["$defs"]
        .as_object()
        .ok_or("the contract has no $defs")?;
    for (resource, definition) in resources {
        let properties = definition["properties"]
            .as_object()
            .ok_or_else(|| format!("{resource} has no properties"))?;
        for (name, property) in properties {
            let mark = property["x-member"]["pii"].as_str().unwrap_or_default();
            assert!(
                MARKS.contains(&mark),
                "{resource}.{name} has no x-member.pii of {MARKS:?}"
            );
            let request = definition["x-member"]["request"] == true;
            assert!(
                mark == "none" || PERSONAL.contains(&resource.as_str()) || request,
                "{resource}.{name} is personal ({mark}) outside {PERSONAL:?} and the request bodies"
            );
        }
    }
    Ok(())
}

#[test]
fn a_contacts_properties_are_its_columns() -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let properties: Vec<&str> = schema["$defs"]["Contact"]["properties"]
        .as_object()
        .ok_or("the contract has no Contact")?
        .keys()
        .map(String::as_str)
        .collect();
    let mut columns = CONTACT_COLUMNS.to_vec();
    columns.sort_unstable();
    let mut properties = properties;
    properties.sort_unstable();
    assert_eq!(properties, columns);
    Ok(())
}

#[test]
fn a_contacts_personal_properties_are_the_sealed_columns() -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let mut personal: Vec<&str> = schema["$defs"]["Contact"]["properties"]
        .as_object()
        .ok_or("the contract has no Contact")?
        .iter()
        .filter(|(_, property)| property["x-member"]["pii"] != "none")
        .map(|(name, _)| name.as_str())
        .collect();
    personal.sort_unstable();
    let mut sealed = SEALED_COLUMNS.to_vec();
    sealed.sort_unstable();
    assert_eq!(personal, sealed);
    Ok(())
}

#[test]
fn a_new_contact_writes_a_contacts_properties_with_their_marks() -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let contact = &schema["$defs"]["Contact"]["properties"];
    let new = schema["$defs"]["NewContact"]["properties"]
        .as_object()
        .ok_or("the contract has no NewContact")?;
    for (name, property) in new {
        assert_eq!(
            property["x-member"]["pii"], contact[name]["x-member"]["pii"],
            "NewContact.{name} is not Contact.{name}"
        );
    }
    Ok(())
}

#[test]
fn the_roster_is_named_by_the_contract() -> Result<(), Box<dyn Error>> {
    assert!(Queries::from_contract(&schema()?).is_ok());
    let mut wrong = schema()?;
    wrong["x-member"]["roster"]["office"] = Value::from("catalog.office; DROP TABLE x");
    assert!(Queries::from_contract(&wrong).is_err());
    Ok(())
}

#[test]
fn a_notification_names_the_kinds_an_interest_does() -> Result<(), Box<dyn Error>> {
    let schema = schema()?;
    let enumeration = |resource: &str, property: &str| {
        schema["$defs"][resource]["properties"][property]["enum"].clone()
    };
    let targets = enumeration("Interest", "target_kind");
    let named = enumeration("Notification", "target_kind");
    let (Some(targets), Some(named)) = (targets.as_array(), named.as_array()) else {
        return Err("no target kinds".into());
    };
    // A notification may also name the member's own business (business_taken_over), which no one follows.
    assert!(targets.iter().all(|target| named.contains(target)));
    assert_eq!(named.len(), targets.len() + 1);
    Ok(())
}
