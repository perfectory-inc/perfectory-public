//! What the contract names, for the routes' document: the listing, the codes and limits of its rules, and what a filter
//! reads of it. `config/listing.contract.json` alone says what each holds.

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
    /// What of it a list names it by: [`HEAD`].
    ListingHead,
    /// Why a member reports a listing.
    ReportReason,
    /// What a reviewer decides on a report.
    ReportDecision,
    /// How many days a decision keeps a lister from listing.
    RestrictDays,
    /// What type of file a photo may be.
    PhotoType,
}

/// What a list of listings to work on names each by.
pub const HEAD: &[&str] = &[
    "listing_id",
    "updated_at",
    "category",
    "deal_type",
    "scope",
    "sale_price_krw",
    "deposit_krw",
    "monthly_rent_krw",
];

/// Where the document says a limit, under which key, and where the contract has it.
#[allow(clippy::literal_string_with_formatting_args)] // `{listing_id}` is the path's own.
const LIMITS: [(&str, &str, &str); 4] = [
    (
        "/components/schemas/NewReport/properties/memo",
        "maxLength",
        "/x-listing/report/memo_max_chars",
    ),
    (
        "/components/schemas/NewUpload/properties/size_bytes",
        "maximum",
        "/x-listing/photo_upload/max_bytes",
    ),
    (
        "/paths/~1v1~1listings~1{listing_id}~1reports/post",
        "x-per-member-per-day",
        "/x-listing/report/per_member_per_day",
    ),
    (
        "/paths/~1v1~1listings~1photos/post",
        "x-per-member-per-day",
        "/x-listing/photo_upload/per_member_per_day",
    ),
];

/// `document`, the routes', as it is published (`generated/openapi/listing.v1.json`): the contract's listing and its
/// definitions under their names, the contract's `x-` keys and notes left out, then what its rules let a caller pick,
/// what a filter reads, and its limits where a caller meets them.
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
    head["description"] = json!("매물의 칸 가운데 목록이 그 매물을 부르는 데 쓰는 것.");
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
    let schemas = document["components"]["schemas"]
        .as_object_mut()
        .context("the routes' document has no schemas")?;
    schemas.extend(defined.as_object().cloned().unwrap_or_default());
    schemas.extend(choices(contract)?);
    schemas.insert("ListingQueryables".to_owned(), queryables(contract)?);
    for (place, key, limit) in LIMITS {
        document
            .pointer_mut(place)
            .and_then(Value::as_object_mut)
            .with_context(|| format!("the routes' document has no {place}"))?
            .insert(key.to_owned(), at(contract, limit)?.clone());
    }
    Ok(document)
}

/// What the contract has at `path`.
fn at<'a>(contract: &'a Value, path: &str) -> anyhow::Result<&'a Value> {
    contract
        .pointer(path)
        .with_context(|| format!("config/listing.contract.json has no {path}"))
}

/// What the contract's rules let a caller pick, by the names the routes give them: codes with their words, or values.
fn choices(contract: &Value) -> anyhow::Result<[(String, Value); 4]> {
    let lines = |path: &str| -> anyhow::Result<&Vec<Value>> {
        at(contract, path)?
            .as_array()
            .with_context(|| format!("config/listing.contract.json {path} is no list"))
    };
    let named = |list: &[Value], code: &str| -> Value {
        list.iter()
            .map(|line| json!({ "const": line[code], "title": line["label"] }))
            .collect()
    };
    let reasons = lines("/x-listing/report/reasons")?;
    let decisions = lines("/x-listing/report/decisions")?;
    let days: Vec<&Value> = decisions
        .iter()
        .filter_map(|decision| decision["days"].as_array())
        .flatten()
        .collect();
    let types = lines("/x-listing/photo_upload/media_types")?;
    Ok([
        (
            "ReportReason",
            json!({ "description": "매물을 신고하는 까닭.", "oneOf": named(reasons, "code") }),
        ),
        (
            "ReportDecision",
            json!({ "description": "신고에 내리는 결정.", "oneOf": named(decisions, "decision") }),
        ),
        (
            "RestrictDays",
            json!({ "description": "올리기를 막는 날수.", "type": "integer", "enum": days }),
        ),
        (
            "PhotoType",
            json!({ "description": "사진 파일의 형식.", "type": "string", "enum": types }),
        ),
    ]
    .map(|(name, schema)| (name.to_owned(), schema)))
}

/// What a filter reads of a listing, written as the filter catalog writes the land's: each field that is a filter, and
/// what the service computes, with how it filters (`x-filter`).
fn queryables(contract: &Value) -> anyhow::Result<Value> {
    let mut read = Map::new();
    for path in ["/properties", "/x-listing/computed"] {
        let declared = at(contract, path)?
            .as_object()
            .with_context(|| format!("config/listing.contract.json {path} is no object"))?;
        for (name, property) in declared {
            let filter = &property["x-listing"]["filter"];
            if filter.is_null() {
                continue;
            }
            let mut queryable = property.clone();
            publish(&mut queryable);
            queryable["x-filter"] = filter.clone();
            read.insert(name.clone(), queryable);
        }
    }
    Ok(json!({
        "title": "ListingQueryables",
        "description": "매물의 목록·개수·지도가 `filter` 로 거르는 매물의 칸.",
        "type": "object",
        "additionalProperties": false,
        "properties": read,
    }))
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
