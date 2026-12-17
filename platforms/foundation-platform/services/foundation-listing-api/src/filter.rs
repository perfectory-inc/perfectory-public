//! The list's filter (root ADR-0658 slice 5): CQL2 in its JSON encoding, Basic CQL2 and `in`, over
//! the properties the contract marks `x-listing.filter` and no other.
//!
//! The service judges it itself over the copy's public documents. The Rust CQL2 libraries do not fit:
//! `cql2` turns on `serde_json`'s `preserve_order` for the whole workspace (its JSON key order) and
//! `ogc-cql2` needs the GEOS and PROJ C libraries.

use std::{cmp::Ordering, collections::BTreeSet};

use anyhow::Context;
use serde_json::{json, Map, Value};

/// The filter language the list takes (`filter-lang`), and the only one.
pub const FILTER_LANG: &str = "cql2-json";

/// The JSON Schema dialect of the queryables document.
const SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The properties a filter may name, and their document (`GET /v1/listings/queryables`).
pub struct Queryables {
    names: BTreeSet<String>,
    /// The OGC API Features Part 3 queryables: a JSON Schema object, one property per filter.
    pub document: Value,
}

impl Queryables {
    /// The contract's filters: its properties with `x-listing.filter`, each published as its schema
    /// with its `x-` keys left out and a `$defs` reference taken in.
    ///
    /// # Errors
    /// The contract has no properties.
    pub fn from_contract(contract: &Value) -> anyhow::Result<Self> {
        let properties = contract["properties"]
            .as_object()
            .context("config/listing.contract.json has no properties")?;
        let mut published = Map::new();
        for (name, property) in properties {
            if property["x-listing"]["filter"].is_null() {
                continue;
            }
            published.insert(name.clone(), queryable(contract, property));
        }
        Ok(Self {
            names: published.keys().cloned().collect(),
            document: json!({
                "$schema": SCHEMA_DIALECT,
                "title": "ListingQueryables",
                "description": "매물 목록·지도·개수가 함께 쓰는 필터 속성.",
                "type": "object",
                "additionalProperties": false,
                "properties": published,
            }),
        })
    }
}

/// A property's schema as a queryable: its own keys less the `x-` ones, a `$defs` reference replaced
/// by what it names.
fn queryable(contract: &Value, property: &Value) -> Value {
    let mut out = Map::new();
    if let Some(Value::String(reference)) = property.get("$ref") {
        if let Some(Value::Object(def)) = reference
            .strip_prefix("#/$defs/")
            .and_then(|name| contract["$defs"].get(name))
        {
            out.extend(def.clone());
        }
    }
    if let Value::Object(own) = property {
        for (key, value) in own {
            if key != "$ref" && !key.starts_with("x-") && key != "$comment" {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(out)
}

/// A comparison of Basic CQL2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

/// A parsed filter.
#[derive(Debug, PartialEq)]
pub enum Filter {
    /// Every one holds.
    And(Vec<Self>),
    /// One holds.
    Or(Vec<Self>),
    /// It does not hold.
    Not(Box<Self>),
    /// The property compared with a value.
    Compare(Comparison, String, Value),
    /// The property is one of the values.
    In(String, Vec<Value>),
    /// The property is null or absent.
    IsNull(String),
}

impl Filter {
    /// `text` in `lang` (none means [`FILTER_LANG`]), naming only `queryables`.
    ///
    /// # Errors
    /// Another language, text that is not CQL2-JSON, an operator outside Basic CQL2 and `in`, or a
    /// property that is no filter: the reason, for the `400`.
    pub fn parse(lang: Option<&str>, text: &str, queryables: &Queryables) -> Result<Self, String> {
        if lang.is_some_and(|lang| lang != FILTER_LANG) {
            return Err(format!("filter-lang is {FILTER_LANG}"));
        }
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("filter is not JSON: {error}"))?;
        expression(&value, &queryables.names)
    }

    /// Whether `listing` is kept: only when the filter is true of it, not false or unknown (a
    /// property it lacks or holds null).
    #[must_use]
    pub fn keeps(&self, listing: &Value) -> bool {
        self.judge(listing) == Some(true)
    }

    /// Three-valued: `None` is unknown.
    fn judge(&self, listing: &Value) -> Option<bool> {
        match self {
            Self::And(all) => all
                .iter()
                .try_fold(true, |known, filter| match filter.judge(listing) {
                    Some(false) => Err(()),
                    Some(true) => Ok(known),
                    None => Ok(false),
                })
                .map_or(Some(false), |known| known.then_some(true)),
            Self::Or(any) => any
                .iter()
                .try_fold(false, |unknown, filter| match filter.judge(listing) {
                    Some(true) => Err(()),
                    Some(false) => Ok(unknown),
                    None => Ok(true),
                })
                .map_or(Some(true), |unknown| (!unknown).then_some(false)),
            Self::Not(filter) => filter.judge(listing).map(|holds| !holds),
            Self::Compare(comparison, property, value) => {
                let ordering = order(present(listing, property)?, value)?;
                Some(match comparison {
                    Comparison::Eq => ordering == Ordering::Equal,
                    Comparison::Ne => ordering != Ordering::Equal,
                    Comparison::Lt => ordering == Ordering::Less,
                    Comparison::Le => ordering != Ordering::Greater,
                    Comparison::Gt => ordering == Ordering::Greater,
                    Comparison::Ge => ordering != Ordering::Less,
                })
            }
            Self::In(property, values) => {
                let held = present(listing, property)?;
                Some(
                    values
                        .iter()
                        .any(|value| order(held, value) == Some(Ordering::Equal)),
                )
            }
            Self::IsNull(property) => Some(present(listing, property).is_none()),
        }
    }
}

/// The listing's value of `property`, `None` when it is absent or null.
fn present<'a>(listing: &'a Value, property: &str) -> Option<&'a Value> {
    listing.get(property).filter(|value| !value.is_null())
}

/// How `held` orders against `value`; `None` when they are of different kinds (or a boolean is
/// ordered, which only `=` and `<>` ask of it, both of which read `Equal`).
fn order(held: &Value, value: &Value) -> Option<Ordering> {
    match (held, value) {
        (Value::Number(a), Value::Number(b)) => a.as_f64()?.partial_cmp(&b.as_f64()?),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

/// One CQL2-JSON expression.
fn expression(value: &Value, names: &BTreeSet<String>) -> Result<Filter, String> {
    let op = value["op"]
        .as_str()
        .ok_or("each expression is an object with an op and args")?;
    let args = value["args"]
        .as_array()
        .ok_or_else(|| format!("{op} has no args array"))?;
    let comparison = match op {
        "and" | "or" => {
            if args.len() < 2 {
                return Err(format!("{op} takes two or more expressions"));
            }
            let all = args
                .iter()
                .map(|arg| expression(arg, names))
                .collect::<Result<_, _>>()?;
            return Ok(if op == "and" {
                Filter::And(all)
            } else {
                Filter::Or(all)
            });
        }
        "not" => {
            let [inner] = args.as_slice() else {
                return Err("not takes one expression".to_owned());
            };
            return Ok(Filter::Not(Box::new(expression(inner, names)?)));
        }
        "isNull" => {
            let [property] = args.as_slice() else {
                return Err("isNull takes one property".to_owned());
            };
            return Ok(Filter::IsNull(property_of(property, names)?));
        }
        "in" => {
            let [property, Value::Array(values)] = args.as_slice() else {
                return Err("in takes a property and an array of values".to_owned());
            };
            let values = values
                .iter()
                .map(|value| literal(value).cloned())
                .collect::<Result<_, _>>()?;
            return Ok(Filter::In(property_of(property, names)?, values));
        }
        "=" => Comparison::Eq,
        "<>" => Comparison::Ne,
        "<" => Comparison::Lt,
        "<=" => Comparison::Le,
        ">" => Comparison::Gt,
        ">=" => Comparison::Ge,
        other => return Err(format!("{other} is not an operator the list takes")),
    };
    let [property, value] = args.as_slice() else {
        return Err(format!("{op} takes a property and a value"));
    };
    Ok(Filter::Compare(
        comparison,
        property_of(property, names)?,
        literal(value)?.clone(),
    ))
}

/// `{"property": name}` naming a filter.
fn property_of(value: &Value, names: &BTreeSet<String>) -> Result<String, String> {
    let name = value["property"]
        .as_str()
        .ok_or("the first argument is a {\"property\": name}")?;
    if names.contains(name) {
        Ok(name.to_owned())
    } else {
        Err(format!(
            "{name} is not a queryable (GET /v1/listings/queryables)"
        ))
    }
}

/// A string, number or boolean.
fn literal(value: &Value) -> Result<&Value, String> {
    match value {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => Ok(value),
        other => Err(format!("{other} is not a string, number or boolean")),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{Filter, Queryables};

    fn queryables() -> anyhow::Result<Queryables> {
        Queryables::from_contract(&crate::schema()?)
    }

    fn keeps(filter: &str, listing: &Value) -> anyhow::Result<bool> {
        Filter::parse(None, filter, &queryables()?)
            .map(|filter| filter.keeps(listing))
            .map_err(anyhow::Error::msg)
    }

    #[test]
    fn the_queryables_are_the_contracts_filters_without_its_own_keys() -> anyhow::Result<()> {
        let document = queryables()?.document;
        let names: Vec<&str> = document["properties"]
            .as_object()
            .map(|properties| properties.keys().map(String::as_str).collect())
            .unwrap_or_default();
        assert_eq!(
            names,
            [
                "asset_type",
                "category",
                "deal_type",
                "deposit_krw",
                "monthly_rent_krw",
                "price_negotiable",
                "primary_pnu",
                "sale_price_krw"
            ]
        );
        // A $defs reference is taken in, and no x- key is published.
        assert_eq!(
            document["properties"]["asset_type"]["enum"],
            json!(["building", "land", "unit"])
        );
        assert!(!document.to_string().contains("x-listing"));
        Ok(())
    }

    #[test]
    fn a_filter_keeps_a_listing_only_when_it_is_true_of_it() -> anyhow::Result<()> {
        let lease = json!({"deal_type": "lease", "deposit_krw": 50_000_000, "monthly_rent_krw": 2_000_000, "category": null});
        let sale = r#"{"op":"=","args":[{"property":"deal_type"},"sale"]}"#;
        assert!(!keeps(sale, &lease)?);
        assert!(keeps(
            &format!(r#"{{"op":"not","args":[{sale}]}}"#),
            &lease
        )?);
        let cheap = r#"{"op":"and","args":[{"op":"in","args":[{"property":"deal_type"},["lease","sale"]]},{"op":"<=","args":[{"property":"deposit_krw"},100000000]}]}"#;
        assert!(keeps(cheap, &lease)?);
        // An absent or null property is unknown: neither it nor its negation keeps the listing.
        let priced = r#"{"op":">=","args":[{"property":"sale_price_krw"},1]}"#;
        assert!(!keeps(priced, &lease)?);
        assert!(!keeps(
            &format!(r#"{{"op":"not","args":[{priced}]}}"#),
            &lease
        )?);
        assert!(keeps(
            &format!(r#"{{"op":"or","args":[{priced},{cheap}]}}"#),
            &lease
        )?);
        assert!(keeps(
            r#"{"op":"isNull","args":[{"property":"category"}]}"#,
            &lease
        )?);
        Ok(())
    }

    #[test]
    fn a_filter_names_only_queryables_in_the_one_language() -> anyhow::Result<()> {
        let queryables = queryables()?;
        let on = |text: &str| Filter::parse(None, text, &queryables);
        assert!(on(r#"{"op":"=","args":[{"property":"place_id"},"x"]}"#).is_err());
        assert!(on(r#"{"op":"like","args":[{"property":"deal_type"},"s%"]}"#).is_err());
        assert!(on(r#"{"op":"=","args":[{"property":"deal_type"},["sale"]]}"#).is_err());
        assert!(on("deal_type = 'sale'").is_err());
        let sale = r#"{"op":"=","args":[{"property":"deal_type"},"sale"]}"#;
        assert!(Filter::parse(Some("cql2-text"), sale, &queryables).is_err());
        assert!(Filter::parse(Some("cql2-json"), sale, &queryables).is_ok());
        Ok(())
    }
}
