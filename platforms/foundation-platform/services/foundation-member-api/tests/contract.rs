//! The member contract: every property says whether it is personal, only a
//! `Contact`, a customer's mail and the request bodies hold personal values, and a contact's properties are the columns
//! it is read from.

use std::{collections::BTreeSet, error::Error};

use foundation_member_api::{
    openapi_document, papers::Takes, schema, CONTACT_COLUMNS, SEALED_COLUMNS,
};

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
    assert!(targets.iter().all(|target| named.contains(target)));
    // What no one follows and a notification names all the same.
    let others: Vec<_> = named
        .iter()
        .filter(|kind| !targets.contains(kind))
        .collect();
    assert_eq!(
        others,
        [
            "business",
            "business_claim",
            "deal_request",
            "deal_lead",
            "brokerage",
            "conversation"
        ]
    );
    Ok(())
}

#[test]
fn an_upload_is_of_the_kinds_and_the_size_the_contract_says_and_its_route_says_the_same(
) -> Result<(), Box<dyn Error>> {
    let (contract, document) = (schema()?, openapi_document()?);
    for (upload, path) in [
        ("paper_upload", "/v1/me/documents"),
        (
            "photo_upload",
            "/v1/me/conversations/{conversation_id}/photos",
        ),
        (
            "photo_upload",
            "/v1/staff/conversations/{conversation_id}/photos",
        ),
    ] {
        let takes = &contract["x-member"][upload];
        let kinds: BTreeSet<_> = takes["media_types"]
            .as_array()
            .ok_or("no kinds")?
            .iter()
            .filter_map(|kind| kind.as_str())
            .collect();
        let route = &document["paths"][path]["post"];
        let said: BTreeSet<_> = route["requestBody"]["content"]
            .as_object()
            .ok_or("the route takes no body")?
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(said, kinds, "{path}");
        let most = takes["max_bytes"].as_u64().ok_or("no size")? / (1024 * 1024);
        let too_large = route["responses"]["413"]["description"].as_str();
        assert!(
            too_large.is_some_and(|said| said.starts_with(&format!("{most}MB"))),
            "{path}: {too_large:?}"
        );
        let takes = Takes::of(&contract, upload)?;
        for (file, kind) in [
            (&b"\xFF\xD8\xFF\xE0"[..], "image/jpeg"),
            (b"\x89PNG\r\n\x1a\n....", "image/png"),
            (b"%PDF-1.7", "application/pdf"),
            (b"RIFF....WEBPVP8 ", "image/webp"),
            (b"GIF89a", "image/gif"),
            (b"RIFF", "none"),
        ] {
            assert_eq!(
                takes.media_type(file),
                Some(kind).filter(|kind| kinds.contains(kind))
            );
        }
    }
    Ok(())
}
