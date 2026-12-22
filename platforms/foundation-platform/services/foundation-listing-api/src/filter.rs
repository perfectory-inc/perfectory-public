//! The list's filter: CQL2 in its JSON encoding, over its queryables alone.
//!
//! Basic CQL2 and `in`, over the properties the contract marks `x-listing.filter` and the place
//! attributes of the filter catalog's `places` section. Each queryable has one owner:
//! a listing property is read from the shown listing's scalar values (`fields` of `listing.listed`), a place attribute
//! from its parcel's (`place`, by its `x-filter.column`). A place attribute whose `x-filter.op` is
//! `prefix` takes CQL2 `like` with a pattern of digits and a final `%`, and no other `like`.
//!
//! The store judges it ([`Filter::condition`]), its names and values all bound. The Rust CQL2 libraries do not fit:
//! `cql2` turns on `serde_json`'s `preserve_order` for the whole workspace (its JSON key order) and
//! `ogc-cql2` needs the GEOS and PROJ C libraries.

use std::collections::BTreeMap;

use anyhow::Context;
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder};

/// The filter language the list takes (`filter-lang`), and the only one.
pub const FILTER_LANG: &str = "cql2-json";

/// The JSON Schema dialect of the queryables document.
const SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The one filter catalog: its `places` section declares the place attributes.
pub const FILTER_CATALOG: &str = include_str!("../../../config/filter-catalog.contract.json");

/// Where a queryable's value is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attribute {
    /// The listing's property of this name, a scalar.
    Listing(String),
    /// The parcel's attribute of this name (a column of `gold.place_filter_attribute`).
    Place(String),
}

/// A queryable: where it is read, and whether it takes a `like` prefix.
#[derive(Debug, Clone)]
struct Queryable {
    attribute: Attribute,
    prefix: bool,
}

/// The properties a filter may name, and their document (`GET /v1/listings/queryables`).
pub struct Queryables {
    names: BTreeMap<String, Queryable>,
    /// The OGC API Features Part 3 queryables: a JSON Schema object, one property per filter.
    pub document: Value,
}

impl Queryables {
    /// The contract's filters (its properties with `x-listing.filter`) and the filter catalog's place
    /// attributes, each published as its schema with its `x-` keys left out and a `$defs` reference
    /// taken in.
    ///
    /// # Errors
    /// The contract or the catalog has no properties, a place attribute has no column, or a name is
    /// both a listing filter and a place attribute (each queryable has one owner).
    pub fn from_contract(contract: &Value) -> anyhow::Result<Self> {
        let properties = contract["properties"]
            .as_object()
            .context("config/listing.contract.json has no properties")?;
        let mut published = Map::new();
        let mut names = BTreeMap::new();
        for (name, property) in properties {
            if property["x-listing"]["filter"].is_null() {
                continue;
            }
            published.insert(name.clone(), queryable(contract, property));
            let attribute = Attribute::Listing(name.clone());
            names.insert(
                name.clone(),
                Queryable {
                    attribute,
                    prefix: false,
                },
            );
        }
        let catalog: Value =
            serde_json::from_str(FILTER_CATALOG).context("the filter catalog is not JSON")?;
        let places = catalog["places"]["properties"]
            .as_object()
            .context("the filter catalog's places section has no properties")?;
        for (name, property) in places {
            let column = property["x-filter"]["column"]
                .as_str()
                .with_context(|| format!("the place attribute {name} has no x-filter.column"))?;
            anyhow::ensure!(
                !names.contains_key(name),
                "{name} is both a listing filter and a place attribute"
            );
            published.insert(name.clone(), queryable(&catalog, property));
            let attribute = Attribute::Place(column.to_owned());
            let prefix = property["x-filter"]["op"] == "prefix";
            names.insert(name.clone(), Queryable { attribute, prefix });
        }
        Ok(Self {
            names,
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

    /// The place attributes the queryables read, each once: what the lane `listing_place_load` keeps of a parcel.
    #[must_use]
    pub fn place_columns(&self) -> Vec<&str> {
        let mut columns: Vec<&str> = self
            .names
            .values()
            .filter_map(|queryable| match &queryable.attribute {
                Attribute::Place(column) => Some(column.as_str()),
                Attribute::Listing(_) => None,
            })
            .collect();
        columns.sort_unstable();
        columns.dedup();
        columns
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
    Compare(Comparison, Attribute, Value),
    /// The property is one of the values.
    In(Attribute, Vec<Value>),
    /// The property is null or absent.
    IsNull(Attribute),
    /// The property is a string that starts with these digits (`like '<digits>%'`).
    Prefix(Attribute, String),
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

    /// This filter as a condition of the query that reads `listing.listed(…) AS l`.
    ///
    /// It is true only of a listing the filter is true of: a property it lacks or holds null, or one of another kind
    /// than the value it is compared with, makes SQL's unknown.
    pub fn condition(&self, query: &mut QueryBuilder<'_, Postgres>) {
        match self {
            Self::And(all) => joined(query, all, " AND "),
            Self::Or(any) => joined(query, any, " OR "),
            Self::Not(filter) => {
                query.push("(NOT ");
                filter.condition(query);
                query.push(")");
            }
            // The kind is asked before the cast: only a CASE keeps that order.
            Self::Compare(comparison, attribute, value) => {
                let (kind, cast) = match value {
                    Value::Number(_) => ("number", "::float8"),
                    Value::Bool(_) => ("boolean", "::boolean"),
                    _ => ("string", " #>> '{}'"),
                };
                query.push("(CASE WHEN jsonb_typeof(");
                attribute.value(query);
                query.push(format!(") = '{kind}' THEN ("));
                attribute.value(query);
                query.push(format!("{cast}) {} ", comparison.sql()));
                match value {
                    Value::Number(number) => query.push_bind(number.as_f64()),
                    Value::Bool(bool) => query.push_bind(*bool),
                    // By code point, as JSON strings compare.
                    other => query
                        .push_bind(other.as_str().map(str::to_owned))
                        .push(" COLLATE \"C\""),
                };
                query.push(" END)");
            }
            Self::In(attribute, values) => {
                query.push("(");
                attribute.value(query);
                query.push(" = ANY(").push_bind(values.clone()).push("))");
            }
            Self::IsNull(attribute) => {
                query.push("(");
                attribute.value(query);
                query.push(" IS NULL)");
            }
            Self::Prefix(attribute, digits) => {
                query.push("starts_with(");
                attribute.value(query);
                query
                    .push(" #>> '{}', ")
                    .push_bind(digits.clone())
                    .push(")");
            }
        }
    }
}

/// `filters`, all of them or one of them, in brackets.
fn joined(query: &mut QueryBuilder<'_, Postgres>, filters: &[Filter], by: &str) {
    for (index, filter) in filters.iter().enumerate() {
        query.push(if index == 0 { "(" } else { by });
        filter.condition(query);
    }
    query.push(")");
}

impl Attribute {
    /// Its value as `jsonb`, SQL's null when it is absent or null.
    fn value(&self, query: &mut QueryBuilder<'_, Postgres>) {
        let (from, name) = match self {
            Self::Listing(name) => ("l.fields", name),
            Self::Place(column) => ("l.place", column),
        };
        query
            .push(format!("nullif({from} -> "))
            .push_bind(name.clone())
            .push("::text, 'null'::jsonb)");
    }
}

impl Comparison {
    const fn sql(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// One CQL2-JSON expression.
fn expression(value: &Value, names: &BTreeMap<String, Queryable>) -> Result<Filter, String> {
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
            return Ok(Filter::IsNull(property_of(property, names)?.attribute));
        }
        "in" => {
            let [property, Value::Array(values)] = args.as_slice() else {
                return Err("in takes a property and an array of values".to_owned());
            };
            let values = values
                .iter()
                .map(|value| literal(value).cloned())
                .collect::<Result<_, _>>()?;
            return Ok(Filter::In(property_of(property, names)?.attribute, values));
        }
        "like" => {
            let [property, Value::String(pattern)] = args.as_slice() else {
                return Err("like takes a property and a pattern".to_owned());
            };
            let queryable = property_of(property, names)?;
            let digits = pattern.strip_suffix('%').filter(|digits| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            });
            return match digits {
                Some(digits) if queryable.prefix => {
                    Ok(Filter::Prefix(queryable.attribute, digits.to_owned()))
                }
                Some(_) => Err("like is taken only by a prefix queryable".to_owned()),
                None => Err("like takes digits and a final %".to_owned()),
            };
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
        property_of(property, names)?.attribute,
        literal(value)?.clone(),
    ))
}

/// `{"property": name}` naming a filter.
fn property_of(value: &Value, names: &BTreeMap<String, Queryable>) -> Result<Queryable, String> {
    let name = value["property"]
        .as_str()
        .ok_or("the first argument is a {\"property\": name}")?;
    names
        .get(name)
        .cloned()
        .ok_or_else(|| format!("{name} is not a queryable (GET /v1/listings/queryables)"))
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

    #[test]
    fn the_queryables_are_the_contracts_filters_without_its_own_keys() -> anyhow::Result<()> {
        let document = queryables()?.document;
        let names: Vec<&str> = document["properties"]
            .as_object()
            .map(|properties| properties.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let catalog: Value = serde_json::from_str(super::FILTER_CATALOG)?;
        let mut expected: Vec<&str> = catalog["places"]["properties"]
            .as_object()
            .map(|places| places.keys().map(String::as_str).collect())
            .unwrap_or_default();
        assert!(expected.contains(&"jimok"));
        expected.extend([
            "asset_type",
            "category",
            "deal_type",
            "deposit_krw",
            "monthly_rent_krw",
            "price_negotiable",
            "primary_pnu",
            "sale_price_krw",
        ]);
        expected.sort_unstable();
        assert_eq!(names, expected);
        // A $defs reference is taken in, and no x- key is published.
        assert_eq!(
            document["properties"]["asset_type"]["enum"],
            json!(["building", "land", "unit"])
        );
        assert!(!document.to_string().contains("x-listing"));
        Ok(())
    }

    #[test]
    fn like_is_a_digit_prefix_on_a_prefix_queryable_alone() -> anyhow::Result<()> {
        let queryables = queryables()?;
        let like = |name: &str, pattern: &str| {
            let filter = json!({"op": "like", "args": [{"property": name}, pattern]});
            Filter::parse(None, &filter.to_string(), &queryables)
        };
        assert!(like("admin_code", "99999%").is_ok());
        assert!(like("admin_code", "9_9%").is_err());
        assert!(like("jimok", "0%").is_err());
        Ok(())
    }

    #[test]
    fn a_condition_binds_every_name_and_value() -> anyhow::Result<()> {
        let filter = Filter::parse(
            None,
            r#"{"op":"or","args":[{"op":"=","args":[{"property":"primary_pnu"},"'; DROP TABLE x"]},{"op":"in","args":[{"property":"jimok"},["08' OR true"]]}]}"#,
            &queryables()?,
        )
        .map_err(anyhow::Error::msg)?;
        let mut query = sqlx::QueryBuilder::new("");
        filter.condition(&mut query);
        for text in ["DROP", "OR true", "jimok", "primary_pnu"] {
            assert!(!query.sql().contains(text), "{text}");
        }
        Ok(())
    }

    /// The store keeps, of a listing's columns, the primary PNU alone beside its attributes (`fields`).
    #[test]
    fn a_listing_filter_is_an_attribute_or_the_primary_pnu() -> anyhow::Result<()> {
        let contract = crate::schema()?;
        let columns: Vec<&String> = contract["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, property)| {
                property["x-listing"]["store"] == "column"
                    && !property["x-listing"]["filter"].is_null()
            })
            .map(|(name, _)| name)
            .collect();
        assert_eq!(columns, ["primary_pnu"]);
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
