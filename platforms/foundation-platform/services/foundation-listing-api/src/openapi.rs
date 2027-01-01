//! The contract's listing by name, for the routes' document: `config/listing.contract.json` alone says what it holds.

use anyhow::Context as _;
use serde_json::{json, Map, Value};
use utoipa::{
    openapi::{schema::Schema, RefOr},
    PartialSchema, ToSchema,
};

macro_rules! resources {
    ($($(#[$says:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$says])*
            pub enum $name {}

            impl PartialSchema for $name {
                fn schema() -> RefOr<Schema> {
                    RefOr::T(Schema::default())
                }
            }

            impl ToSchema for $name {}
        )*
    };
}

resources! {
    /// The contract's listing.
    Listing,
    /// What of it a member writes: [`Listing`] without what the service sets.
    ListingFields,
    /// What of it a list says: [`HEAD`].
    ListingHead,
}

/// What a list says of each listing's own fields.
pub const HEAD: &[&str] = &[
    "listing_id",
    "updated_at",
    "category",
    "deal_type",
    "transaction_method",
    "visibility",
    "scope",
    "sale_price_krw",
    "deposit_krw",
    "monthly_rent_krw",
    "leaseback",
];

/// `document`, the routes', as it is published (`generated/openapi/listing.v1.json`): the contract's listing and its
/// definitions under their names, the contract's `x-` keys and notes left out.
///
/// # Errors
/// The contract or the document has no such part.
pub fn document(mut document: Value, contract: &Value) -> anyhow::Result<Value> {
    let mut defined = contract["$defs"]
        .as_object()
        .context("config/listing.contract.json has no $defs")?
        .clone();
    let mut listing = Map::new();
    for key in [
        "title",
        "description",
        "type",
        "additionalProperties",
        "required",
        "allOf",
        "properties",
    ] {
        let part = contract
            .get(key)
            .with_context(|| format!("config/listing.contract.json has no {key}"))?;
        listing.insert(key.to_owned(), part.clone());
    }
    let mut head = Value::Object(listing.clone());
    head["title"] = json!("ListingHead");
    head["description"] = json!("매물의 칸 가운데 목록이 싣는 것.");
    if let Some(head) = head.as_object_mut() {
        head.remove("allOf");
        if let Some(properties) = head["properties"].as_object_mut() {
            properties.retain(|name, _| HEAD.contains(&name.as_str()));
        }
        if let Some(required) = head["required"].as_array_mut() {
            required.retain(|name| HEAD.iter().any(|kept| name == kept));
        }
    }
    let mut written = Value::Object(listing.clone());
    written["title"] = json!("ListingFields");
    written["description"] =
        json!("회원이 적는 매물의 칸. 서비스가 정하는 칸은 보내도 버리고 서비스의 값을 적는다.");
    let set_by_service: Vec<&String> = contract["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, property)| !property["x-listing"]["set_by"].is_null())
        .map(|(name, _)| name)
        .collect();
    if let Some(properties) = written["properties"].as_object_mut() {
        properties.retain(|name, _| !set_by_service.contains(&name));
    }
    if let Some(required) = written["required"].as_array_mut() {
        required.retain(|name| !set_by_service.iter().any(|set| name == set.as_str()));
    }
    // A listing goes back as it was read: what the service sets of it is no error.
    if let Some(written) = written.as_object_mut() {
        written.remove("additionalProperties");
    }
    defined.insert("Listing".to_owned(), Value::Object(listing));
    defined.insert("ListingFields".to_owned(), written);
    defined.insert("ListingHead".to_owned(), head);
    let mut defined = Value::Object(defined);
    publish(&mut defined);
    document["info"] = json!({ "title": "Perfectory listing API", "version": "1" });
    document["components"]["schemas"]
        .as_object_mut()
        .context("the routes' document has no schemas")?
        .extend(defined.as_object().cloned().unwrap_or_default());
    Ok(document)
}

/// Leaves out the contract's `x-` keys and notes and points its `$defs` references at the components.
fn publish(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.starts_with("x-") && key != "$comment");
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                *reference = reference.replace("#/$defs/", "#/components/schemas/");
            }
            map.values_mut().for_each(publish);
        }
        Value::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}
