//! A listing's fields: the contract that checks them, what the service writes of them itself, and what is read off them.
//!
//! No field is declared here. `config/listing.contract.json` declares them, every member's write is checked with it, and
//! a listing's fields are kept as they are in its shape. The rules JSON Schema has no word for (the same building twice,
//! a building at a parcel the listing does not name) are here once.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Context as _};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use service_shell::Violation;
use uuid::Uuid;

use crate::{listing::state::Way, report::rules::Reporting, validity::Validity};

/// The one definition of a listing's fields.
pub const CONTRACT: &str = include_str!("../../../config/listing.contract.json");

/// A listing's fields, as the contract shapes them.
pub type Fields = Map<String, Value>;

/// The fields of a listing that its row says beside them.
pub const OF_THE_ROW: [&str; 4] = ["listing_id", "version", "published_at", "updated_at"];

/// The contract as JSON.
///
/// # Errors
/// The contract is not JSON.
pub fn schema() -> anyhow::Result<Value> {
    serde_json::from_str(CONTRACT).context("config/listing.contract.json is not JSON")
}

/// What an office's advertisement of a building must say that only its lister knows (`x-listing.advertised`).
#[derive(Debug, Deserialize)]
struct Advertised {
    /// Where: `a`, or `a/*/b` of any line of a list.
    field: String,
    /// What its lister is asked to do about it.
    ask: String,
}

/// The contract, ready to check a write.
#[derive(Debug)]
pub struct Contract {
    /// The contract's `$id`, which every version records.
    pub id: String,
    /// What a report may say and how a reviewer decides it.
    pub report: Reporting,
    /// When a published listing is asked whether it is offered still.
    pub validity: Validity,
    /// The role keys a reviewer's token holds one of.
    pub reviewers: BTreeSet<String>,
    /// The role keys the platform brokerage's agent holds one of.
    pub deal_agents: BTreeSet<String>,
    validator: jsonschema::Validator,
    /// The service's own fields: what a member sends of them is left out.
    set_by_service: BTreeSet<String>,
    /// The fields a filter reads.
    filterable: BTreeSet<String>,
    /// The fields a review checks, and of a list what of each of its lines: nothing named is the whole line.
    review_again_on: BTreeMap<String, Vec<String>>,
    advertised: Vec<Advertised>,
}

impl Contract {
    /// The contract, its formats (`uuid`, `date`) asserted.
    ///
    /// # Errors
    /// The contract is not JSON, not a schema, or lacks what the service reads of it.
    pub fn load() -> anyhow::Result<Self> {
        let mut schema = schema()?;
        let declared = schema["x-listing"].take();
        let properties = schema["properties"]
            .as_object()
            .context("config/listing.contract.json has no properties")?;
        let marked = |key: &str| {
            properties
                .iter()
                .filter(|(_, property)| !property["x-listing"][key].is_null())
                .map(|(name, _)| name.clone())
                .collect::<BTreeSet<_>>()
        };
        let (set_by_service, filterable) = (marked("set_by"), marked("filter"));
        let id = schema["$id"]
            .as_str()
            .context("config/listing.contract.json has no $id")?
            .to_owned();
        // What the row says is no part of the fields.
        schema["required"]
            .as_array_mut()
            .context("config/listing.contract.json has no required")?
            .retain(|name| !OF_THE_ROW.iter().any(|row| name == row));
        let read = |name: &str| format!("config/listing.contract.json x-listing.{name}");
        let paths: Vec<String> = serde_json::from_value(declared["review_again_on"].clone())
            .with_context(|| read("review_again_on"))?;
        let mut review_again_on = BTreeMap::<String, Vec<String>>::new();
        for path in &paths {
            let mut parts = path.split('/');
            let name = parts.next().unwrap_or_default().to_owned();
            // `a`, `a/*` or `a/*/b`.
            let of_each = review_again_on.entry(name).or_default();
            of_each.extend(parts.nth(1).map(str::to_owned));
        }
        Ok(Self {
            id,
            report: serde_json::from_value(declared["report"].clone())
                .with_context(|| read("report"))?,
            validity: serde_json::from_value(declared["validity"].clone())
                .with_context(|| read("validity"))?,
            reviewers: serde_json::from_value(declared["reviewers"].clone())
                .with_context(|| read("reviewers"))?,
            validator: jsonschema::options()
                .should_validate_formats(true)
                .build(&schema)
                .map_err(|error| {
                    anyhow!("config/listing.contract.json is not a schema: {error}")
                })?,
            deal_agents: serde_json::from_value(declared["deal_agents"].clone())
                .with_context(|| read("deal_agents"))?,
            set_by_service,
            filterable,
            review_again_on,
            advertised: serde_json::from_value(declared["advertised"].clone())
                .with_context(|| read("advertised"))?,
        })
    }

    /// What `sent` writes of a listing sold by `way` that said `before`: the service's own fields left out, and each space
    /// with its id, the one it had when the member sends it back.
    #[must_use]
    pub fn written(&self, mut sent: Fields, before: Option<&Fields>, way: Way) -> Fields {
        sent.retain(|name, _| !self.set_by_service.contains(name));
        if let Some(kept) = before.and_then(|before| before.get("listing_source")) {
            sent.insert("listing_source".to_owned(), kept.clone());
        }
        sent.insert(
            "transaction_method".to_owned(),
            json!(match way {
                Way::Direct => "direct",
                Way::Brokered => "brokerage",
            }),
        );
        for parcel in lines_mut(&mut sent, "parcels") {
            parcel.remove("place_id");
            parcel.remove("place_unresolved_reason");
        }
        let mut had: BTreeSet<String> = before
            .into_iter()
            .flat_map(|before| lines(before, "spaces"))
            .filter_map(|space| Some(space.get("space_id")?.as_str()?.to_owned()))
            .collect();
        for space in lines_mut(&mut sent, "spaces") {
            let kept = space
                .get("space_id")
                .and_then(Value::as_str)
                .is_some_and(|id| had.remove(id));
            if !kept {
                space.insert("space_id".to_owned(), json!(Uuid::now_v7()));
            }
        }
        sent
    }

    /// Every way `fields` are not a listing's.
    #[must_use]
    pub fn violations(&self, fields: &Fields) -> Vec<Violation> {
        let mut found: Vec<Violation> = self
            .validator
            .iter_errors(&Value::Object(fields.clone()))
            .flat_map(|error| fields_at(&error))
            .map(|field| Violation {
                field,
                detail: "값이 맞지 않습니다.".to_owned(),
            })
            .collect();
        found.extend(twice(fields));
        found.dedup();
        found
    }

    /// What an office must say to advertise `fields` and they leave out (`x-listing.advertised`), each at the field to
    /// write it in: of a list, its first line's. Of land nothing is asked.
    #[must_use]
    pub fn missing(&self, fields: &Fields) -> Vec<Violation> {
        let is = |name: &str, value: &str| fields.get(name).is_some_and(|said| said == value);
        if is("category", "land") {
            return Vec::new();
        }
        // A day to come says nothing without the day.
        let dayless =
            is("move_in_type", "date_specified") && !fields.contains_key("available_from");
        self.advertised
            .iter()
            .filter(|asked| {
                !says(fields, &asked.field) || (dayless && asked.field == "move_in_type")
            })
            .map(|asked| Violation {
                field: asked.field.replace("/*", "[0]").replace('/', "."),
                detail: asked.ask.clone(),
            })
            .collect()
    }

    /// The values the filters read, and the form ([`form`]).
    #[must_use]
    pub fn filterable(&self, fields: &Fields) -> Value {
        let mut read: Fields = fields
            .iter()
            .filter(|(name, _)| self.filterable.contains(*name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if let Some(form) = form(fields) {
            read.insert("form".to_owned(), json!(form));
        }
        Value::Object(read)
    }

    /// Whether `after` changes what a review checked of `before`: where the property is, or how much of it is offered.
    /// The lines of a list are compared whole and in no order: put in another order they are the same, and one that takes
    /// another's area is not. A parcel is compared by its place: the same land under another number is the same.
    #[must_use]
    pub fn reviews_again(&self, before: &Fields, after: &Fields) -> bool {
        let places = places([before, after]);
        let answered = first_answer(before, after, &places);
        self.review_again_on
            .iter()
            .filter(|(name, _)| !answered.contains(&name.as_str()))
            .any(|(name, of_each)| {
                let [was, is] =
                    [before, after].map(|fields| checked(fields, name, of_each, &places));
                was != is
            })
    }
}

/// The fields an error of the contract is about, each `a.b[0]`.
fn fields_at(error: &jsonschema::ValidationError<'_>) -> Vec<String> {
    use jsonschema::error::ValidationErrorKind;
    let mut field = String::new();
    for part in error.instance_path().as_str().split('/').skip(1) {
        if part.bytes().all(|byte| byte.is_ascii_digit()) {
            field.push('[');
            field.push_str(part);
            field.push(']');
        } else {
            if !field.is_empty() {
                field.push('.');
            }
            field.push_str(part);
        }
    }
    // One that is missing, and one the contract does not have, is named itself and not what holds it.
    let names: Vec<&str> = match error.kind() {
        ValidationErrorKind::Required { property } => property.as_str().into_iter().collect(),
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            unexpected.iter().map(String::as_str).collect()
        }
        _ => Vec::new(),
    };
    if names.is_empty() {
        return vec![field];
    }
    if !field.is_empty() {
        field.push('.');
    }
    names
        .into_iter()
        .map(|name| format!("{field}{name}"))
        .collect()
}

/// The lines of the list `name`.
pub fn lines<'a>(fields: &'a Fields, name: &str) -> impl Iterator<Item = &'a Fields> {
    fields
        .get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
}

/// The lines of the list `name`, to be written.
pub fn lines_mut<'a>(fields: &'a mut Fields, name: &str) -> impl Iterator<Item = &'a mut Fields> {
    fields
        .get_mut(name)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
}

/// The place of each parcel number `versions` say, where one of them has it.
pub(crate) fn places<'a>(
    versions: impl IntoIterator<Item = &'a Fields>,
) -> BTreeMap<String, String> {
    versions
        .into_iter()
        .flat_map(|fields| lines(fields, "parcels"))
        .filter_map(|parcel| {
            let text = |name: &str| parcel.get(name)?.as_str().map(str::to_owned);
            Some((text("pnu")?, text("place_id")?))
        })
        .collect()
}

/// The land the parcel number of `line` names: its place, of `places`, and the number itself while it has none.
fn land<'a>(line: &'a Fields, places: &'a BTreeMap<String, String>) -> Option<&'a str> {
    let pnu = line.get("pnu")?.as_str()?;
    Some(places.get(pnu).map_or(pnu, String::as_str))
}

/// What is said twice, or of a parcel the listing does not name.
fn twice(fields: &Fields) -> Vec<Violation> {
    let mut found = Vec::new();
    let mut say = |field: String, detail: &str| {
        found.push(Violation {
            field,
            detail: detail.to_owned(),
        });
    };
    let mut parcels = BTreeSet::new();
    let mut places = BTreeSet::new();
    for (at, parcel) in lines(fields, "parcels").enumerate() {
        let new = parcel
            .get("pnu")
            .and_then(Value::as_str)
            .is_none_or(|pnu| parcels.insert(pnu));
        let elsewhere = parcel
            .get("place_id")
            .and_then(Value::as_str)
            .is_none_or(|place| places.insert(place));
        if !new || !elsewhere {
            say(format!("parcels[{at}].pnu"), "같은 필지가 두 번 있습니다.");
        }
    }
    let mut spaces = BTreeSet::new();
    for (at, space) in lines(fields, "spaces").enumerate() {
        let text = |name: &str| space.get(name).and_then(Value::as_str);
        if text("pnu").is_some_and(|pnu| !parcels.contains(pnu)) {
            say(format!("spaces[{at}].pnu"), "매물에 적은 필지가 아닙니다.");
        }
        let (building, unit) = (text("building_register_key"), text("unit_id"));
        // One the register does not name may be there more than once, and so may parts of one building.
        let named = building.is_some() || unit.is_some();
        let part = ["name", "floors", "area_m2"].map(|name| space.get(name).map(Value::to_string));
        if named && !spaces.insert((building, unit, part)) {
            say(
                format!("spaces[{at}].building_register_key"),
                "같은 건물이나 호가 두 번 있습니다.",
            );
        }
    }
    found
}

/// What a listing must say though the contract lets it be left out: one imported before the question was asked has no
/// answer, and stays so until its lister gives one.
#[must_use]
pub fn unsaid(before: Option<&Fields>, fields: &Fields) -> Vec<Violation> {
    ["category", "scope"]
        .into_iter()
        .filter(|name| before.is_none_or(|before| before.contains_key(*name)))
        .filter(|name| !fields.contains_key(*name))
        .map(|name| Violation {
            field: name.to_owned(),
            detail: "골라 주세요.".to_owned(),
        })
        .collect()
}

/// Whether `fields` say anything at `path` (`a`, `a/*/b`): of a list's lines one that does is enough, and an empty list
/// says nothing.
fn says(fields: &Fields, path: &str) -> bool {
    let mut parts = path.split('/');
    let mut found: Vec<&Value> = parts
        .next()
        .and_then(|name| fields.get(name))
        .into_iter()
        .collect();
    for part in parts {
        found = found
            .into_iter()
            .flat_map(|value| match part {
                "*" => value.as_array().into_iter().flatten().collect(),
                name => value.get(name).into_iter().collect::<Vec<_>>(),
            })
            .collect();
    }
    found
        .iter()
        .any(|value| value.as_array().is_none_or(|lines| !lines.is_empty()))
}

/// Whether one of the spaces is a unit or a part of a building.
fn names_a_part(fields: &Fields) -> bool {
    lines(fields, "spaces").any(|space| {
        ["unit_id", "floors", "area_m2", "name"]
            .iter()
            .any(|name| space.contains_key(*name))
    })
}

/// Whether a building is offered whole or a unit or a part of it, none when the listing names no building.
pub(crate) fn form(fields: &Fields) -> Option<&'static str> {
    if fields.get("scope").is_some_and(|scope| scope == "part") || names_a_part(fields) {
        Some("unit_or_part")
    } else {
        lines(fields, "spaces").next().map(|_| "whole_building")
    }
}

/// What a review checks of the field `name`: its value, or of a list `of_each` of its lines (the whole line when that is
/// empty), sorted; a parcel's number as its [`land`].
fn checked(
    fields: &Fields,
    name: &str,
    of_each: &[String],
    places: &BTreeMap<String, String>,
) -> Vec<String> {
    let line = |line: &Value| match (of_each, line.as_object()) {
        ([_, ..], Some(line)) => of_each
            .iter()
            .map(|name| match name.as_str() {
                "pnu" => json!(land(line, places)),
                name => json!(line.get(name)),
            })
            .collect::<Value>()
            .to_string(),
        _ => line.to_string(),
    };
    let mut said = match fields.get(name) {
        Some(Value::Array(lines)) => lines.iter().map(line).collect(),
        Some(value) => vec![value.to_string()],
        None => Vec::new(),
    };
    said.sort_unstable();
    said
}

/// The fields that `after` answers for the first time of a listing that never said what it offers (`scope`): an answer to a
/// blank, no change. Its spaces go with it while they are the same property told closer: each is a building named before,
/// or one where a building was left unnamed, and all of it leaves none out. One that named a unit or a part says nothing
/// new of it.
fn first_answer(
    before: &Fields,
    after: &Fields,
    places: &BTreeMap<String, String>,
) -> &'static [&'static str] {
    let Some(scope) = after.get("scope").filter(|_| !before.contains_key("scope")) else {
        return &[];
    };
    let a_part = scope == "part";
    if names_a_part(before) {
        return if a_part { &["scope"] } else { &[] };
    }
    let is_of = |now: &Fields, was: &Fields| {
        land(now, places) == land(was, places)
            && was
                .get("building_register_key")
                .is_none_or(|key| now.get("building_register_key") == Some(key))
    };
    let (was, is) = (|| lines(before, "spaces"), || lines(after, "spaces"));
    let none_new = was().next().is_none() || is().all(|now| was().any(|was| is_of(now, was)));
    let none_left_out = a_part || was().all(|was| is().any(|now| is_of(now, was)));
    if none_new && none_left_out {
        &["scope", "spaces"]
    } else {
        &["scope"]
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::{json, Value};

    use super::{Contract, Fields};
    use crate::listing::state::Way;

    const PNU: &str = "9999900101100010000";
    const OTHER: &str = "9999900101100020000";

    fn fields(changed: &Value) -> Fields {
        let mut fields = json!({
            "category": "factory", "transaction_method": "direct", "deal_type": "sale", "sale_price_krw": 1,
            "visibility": "public", "scope": "all", "parcels": [{ "pnu": PNU }],
            "spaces": [{ "pnu": PNU, "building_register_key": "9" }],
        });
        for (name, value) in changed.as_object().into_iter().flatten() {
            if value.is_null() {
                fields.as_object_mut().expect("an object").remove(name);
            } else {
                fields[name] = value.clone();
            }
        }
        fields.as_object().expect("an object").clone()
    }

    #[test]
    fn what_a_listing_may_not_say_is_named_at_its_field() -> anyhow::Result<()> {
        let contract = Contract::load()?;
        let space = json!({ "pnu": PNU, "building_register_key": "9" });
        for (changed, at) in [
            (json!({}), None),
            (json!({ "sale_price_krw": null }), Some("sale_price_krw")),
            (json!({ "parcels": [] }), Some("parcels")),
            (
                json!({ "parcels": [{ "pnu": PNU }, { "pnu": PNU }] }),
                Some("parcels[1].pnu"),
            ),
            (
                json!({ "spaces": [space, space] }),
                Some("spaces[1].building_register_key"),
            ),
            (json!({ "spaces": [{ "pnu": PNU }, { "pnu": PNU }] }), None),
            (
                json!({ "spaces": [{ "pnu": OTHER }] }),
                Some("spaces[0].pnu"),
            ),
            (json!({ "category": "land" }), Some("spaces")),
            (json!({ "category": "land", "spaces": [] }), None),
            (
                json!({ "category": "land", "spaces": [], "scope": "building_only" }),
                Some("scope"),
            ),
            (
                json!({ "spaces": [{ "pnu": PNU, "area_m2": 3.5 }] }),
                Some("spaces[0]"),
            ),
            (
                json!({ "spaces": [{ "pnu": PNU, "area_m2": 3.5 }], "scope": "part" }),
                None,
            ),
            (
                json!({ "scope": "part", "excluded_place_ids": ["x"] }),
                Some("excluded_place_ids"),
            ),
            (
                json!({ "occupancy": { "kind": "vacant", "deposit_krw": 1 } }),
                Some("occupancy.deposit_krw"),
            ),
            (
                json!({ "occupancy": { "kind": "tenant_occupied", "deposit_krw": 1 } }),
                None,
            ),
            (
                json!({ "occupancy": { "kind": "partly_occupied", "deposit_krw": 1, "monthly_rent_krw": 1 } }),
                None,
            ),
            (
                json!({ "leaseback": { "months": 12 }, "whole_company": true }),
                None,
            ),
            (
                json!({ "deal_type": "lease", "deposit_krw": 1, "monthly_rent_krw": 1, "whole_company": true }),
                Some("whole_company"),
            ),
            (
                json!({ "deal_type": "lease", "deposit_krw": 1, "monthly_rent_krw": 1, "scope": "building_only" }),
                Some("scope"),
            ),
            // One imported before the question was asked.
            (json!({ "scope": null, "category": null }), None),
            (json!({ "heating": 1 }), Some("heating")),
            (
                json!({ "spaces": [{ "pnu": PNU, "facilities": { "has_dock": true, "heating": 1 } }] }),
                Some("spaces[0].facilities.heating"),
            ),
        ] {
            let found = contract.violations(&fields(&changed));
            let named: Vec<&str> = found.iter().map(|one| one.field.as_str()).collect();
            let as_said = at.map_or(named.is_empty(), |at| named.contains(&at));
            assert!(as_said, "{changed} {named:?}");
        }
        Ok(())
    }

    #[test]
    fn what_an_office_must_advertise_is_missing_until_one_of_its_buildings_says_it(
    ) -> anyhow::Result<()> {
        let contract = Contract::load()?;
        let (toward, toilets) = (
            "spaces[0].facilities.directions",
            "spaces[0].facilities.toilet_count",
        );
        let bare = json!({ "pnu": PNU, "building_register_key": "8" });
        let with = |facilities: Value| json!([bare, { "pnu": PNU, "building_register_key": "9", "facilities": facilities }]);
        let all = with(json!({ "directions": ["south"], "toilet_count": 0 }));
        let now = json!({ "move_in_type": "immediate", "spaces": all });
        for (changed, missing) in [
            (now, vec![]),
            (json!({}), vec!["move_in_type", toward, toilets]),
            (json!({ "spaces": all }), vec!["move_in_type"]),
            (
                json!({ "move_in_type": "date_specified", "spaces": all }),
                vec!["move_in_type"],
            ),
            (
                json!({ "move_in_type": "date_specified", "available_from": "2099-01-01", "spaces": all }),
                vec![],
            ),
            (
                json!({ "move_in_type": "immediate", "spaces": with(json!({ "directions": [], "toilet_count": 2 })) }),
                vec![toward],
            ),
            (
                json!({ "move_in_type": "immediate", "spaces": with(json!({ "directions": ["south"] })) }),
                vec![toilets],
            ),
            (
                json!({ "move_in_type": "immediate", "spaces": [] }),
                vec!["spaces", toward, toilets],
            ),
            (json!({ "category": "land", "spaces": [] }), vec![]),
        ] {
            let said = fields(&changed);
            assert_eq!(contract.violations(&said).len(), 0, "{changed}");
            let found = contract.missing(&said);
            let named: Vec<&str> = found.iter().map(|one| one.field.as_str()).collect();
            assert_eq!(named, missing, "{changed}");
        }
        Ok(())
    }

    #[test]
    fn only_one_that_never_said_may_leave_the_question_open() {
        let (said, blank) = (fields(&json!({})), fields(&json!({ "scope": null })));
        let open = |before: Option<&Fields>, after: &Fields| super::unsaid(before, after).len();
        assert_eq!(open(None, &said), 0);
        assert_eq!(open(None, &blank), 1);
        assert_eq!(open(Some(&said), &blank), 1);
        assert_eq!(open(Some(&blank), &blank), 0);
    }

    #[test]
    fn a_member_writes_none_of_the_services_fields_and_a_space_keeps_its_id() -> anyhow::Result<()>
    {
        let contract = Contract::load()?;
        let mut sent = fields(&json!({
            "listing_id": "x", "version": 9, "real_ownership_verified": true, "listing_source": "admin",
            "transaction_method": "brokerage", "parcels": [{ "pnu": PNU, "place_id": "p" }],
        }));
        let first = contract.written(sent.clone(), None, Way::Direct);
        for name in [
            "listing_id",
            "version",
            "real_ownership_verified",
            "listing_source",
        ] {
            assert!(!first.contains_key(name), "{name}");
        }
        assert_eq!(first["transaction_method"], "direct");
        assert_eq!(first["parcels"], json!([{ "pnu": PNU }]));
        let id = first["spaces"][0]["space_id"].clone();
        assert!(id.is_string());
        let line = json!({ "pnu": PNU, "space_id": id, "building_register_key": "9" });
        // The same id twice is one line and a new one; an id the listing never had is a new one.
        sent.insert("spaces".to_owned(), json!([line, line]));
        let second = contract.written(sent.clone(), Some(&first), Way::Direct);
        assert_eq!(second["spaces"][0]["space_id"], id);
        assert_ne!(second["spaces"][1]["space_id"], id);
        let other = contract.written(sent, None, Way::Direct);
        assert_ne!(other["spaces"][0]["space_id"], id);
        Ok(())
    }

    #[test]
    fn only_what_a_review_checked_sends_a_listing_back() -> anyhow::Result<()> {
        let contract = Contract::load()?;
        let (a, b) = (
            json!({ "pnu": PNU, "building_register_key": "9" }),
            json!({ "pnu": PNU, "building_register_key": "8" }),
        );
        let unit = json!({ "pnu": PNU, "unit_id": "00000000-0000-4000-8000-000000000001" });
        let part = |key: &str, area: f64| json!({ "pnu": PNU, "building_register_key": key, "area_m2": area });
        let (small, large) = (part("9", 10.0), part("9", 90.0));
        let (small_b, large_b) = (part("8", 10.0), part("8", 90.0));
        let two = json!([{ "pnu": PNU }, { "pnu": OTHER }]);
        let unsaid = json!({ "scope": null });
        let at = |pnu: &str, place: &str| {
            json!({ "parcels": [{ "pnu": pnu, "place_id": place }],
                "spaces": [{ "pnu": pnu, "building_register_key": "9" }] })
        };
        for (was, is, again) in [
            (
                json!({}),
                json!({ "sale_price_krw": 2, "tags": ["x"] }),
                false,
            ),
            (
                json!({}),
                json!({ "spaces": [{ "pnu": PNU, "building_register_key": "9", "facility_type": "other" }] }),
                false,
            ),
            (
                json!({ "spaces": [a, b] }),
                json!({ "spaces": [b, a] }),
                false,
            ),
            (json!({}), json!({ "spaces": [b] }), true),
            (json!({}), json!({ "parcels": [{ "pnu": OTHER }] }), true),
            // The same land under another number, another land, and one whose place was not known before.
            (at(PNU, "p"), at(OTHER, "p"), false),
            (at(PNU, "p"), at(OTHER, "q"), true),
            (json!({}), at(PNU, "p"), false),
            (json!({}), json!({ "excluded_place_ids": ["x"] }), true),
            (json!({}), json!({ "scope": "building_only" }), true),
            (unsaid.clone(), json!({ "scope": "building_only" }), false),
            (
                unsaid.clone(),
                json!({ "parcels": [{ "pnu": OTHER }] }),
                true,
            ),
            // The first answer may tell the same property closer, not name another.
            (unsaid.clone(), json!({ "spaces": [b] }), true),
            (unsaid.clone(), json!({ "spaces": [a, b] }), true),
            (
                unsaid.clone(),
                json!({ "scope": "part", "spaces": [small] }),
                false,
            ),
            (
                unsaid.clone(),
                json!({ "scope": "part", "spaces": [small_b] }),
                true,
            ),
            (unsaid, json!({ "scope": "part", "spaces": [unit] }), true),
            (
                json!({ "scope": null, "spaces": [{ "pnu": PNU }] }),
                json!({ "scope": "part", "spaces": [unit] }),
                false,
            ),
            (
                json!({ "scope": null, "spaces": [{ "pnu": PNU }] }),
                json!({ "spaces": [a, b] }),
                false,
            ),
            (
                json!({ "scope": null, "parcels": two, "spaces": [{ "pnu": PNU }] }),
                json!({ "parcels": two, "spaces": [a, { "pnu": OTHER, "building_register_key": "9" }] }),
                true,
            ),
            // Two lines that take each other's area are other lines.
            (
                json!({ "scope": "part", "spaces": [small, large_b] }),
                json!({ "scope": "part", "spaces": [small_b, large] }),
                true,
            ),
            (
                json!({ "scope": null, "spaces": [unit] }),
                json!({ "scope": "part", "spaces": [unit] }),
                false,
            ),
            (
                json!({ "scope": null, "spaces": [unit] }),
                json!({ "scope": "all" }),
                true,
            ),
        ] {
            let said = contract.reviews_again(&fields(&was), &fields(&is));
            assert_eq!(said, again, "{was} -> {is}");
        }
        Ok(())
    }

    #[test]
    fn the_filters_read_the_contracts_own_and_the_form() -> anyhow::Result<()> {
        let contract = Contract::load()?;
        let form = |changed: Value| contract.filterable(&fields(&changed))["form"].clone();
        assert_eq!(
            contract.filterable(&fields(&json!({ "tags": ["x"] }))),
            json!({ "category": "factory", "transaction_method": "direct", "deal_type": "sale", "sale_price_krw": 1,
                    "form": "whole_building" })
        );
        assert_eq!(form(json!({ "scope": "part" })), "unit_or_part");
        assert_eq!(
            form(json!({ "spaces": [{ "pnu": PNU, "name": "101" }] })),
            "unit_or_part"
        );
        assert_eq!(form(json!({ "spaces": [] })), Value::Null);
        Ok(())
    }
}
