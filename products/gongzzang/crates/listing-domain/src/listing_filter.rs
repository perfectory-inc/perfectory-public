//! Listing filters: one catalog-driven type for the card list, the map markers and their count.
//!
//! The listings section of the platform filter catalog (root ADR-0655 E4, SSOT item 4) declares every filter:
//! its wire name, value type, bounds and how the server applies it. This module reads that file;
//! no filter is spelled in code. A value list a filter references is the Rust enum the
//! `OpenAPI` document publishes under the same name.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use shared_kernel::land_use_type::LandUseType;
use shared_kernel::listing_type::ListingType;
use shared_kernel::transaction_type::TransactionType;
use thiserror::Error;

use crate::filter_catalog::LISTING_FILTER_CATALOG;

/// Hash of the empty filter: every public active listing.
pub const ALL_ACTIVE_LISTING_MARKER_FILTER_HASH: &str = "all-active-v1";

/// Prefix of a non-empty filter's hash; the rest is the SHA-256 of its canonical JSON.
const FILTER_HASH_PREFIX: &str = "lst_filter_v2_";

/// How a filter applies to its column (the catalog's `x-filter.op`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// The column equals one of the values.
    In,
    /// The column is at least the value.
    Gte,
    /// The column is at most the value.
    Lte,
    /// The column starts with the value.
    Prefix,
    /// The column equals the value.
    Eq,
}

/// A filter's validated value.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterValue {
    /// Sorted, deduplicated values of a value list.
    Texts(Vec<String>),
    /// A JSON Schema `number`.
    Number(f64),
    /// A JSON Schema `integer`.
    Integer(i64),
    /// A string (a pattern-checked string or one value of a value list).
    Text(String),
}

/// One filter as the database applies it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterClause<'a> {
    /// The column (the catalog's `x-filter.column`).
    pub column: &'static str,
    /// How the value applies.
    pub op: FilterOp,
    /// The value.
    pub value: &'a FilterValue,
}

/// A filter request the catalog refuses.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ListingFilterError {
    /// The catalog file itself is malformed.
    #[error("listing filter catalog is malformed: {0}")]
    Catalog(String),
    /// A name the catalog does not declare.
    #[error("unknown listing filter: {0}")]
    Unknown(String),
    /// A value the catalog's type, bounds or value list refuses.
    #[error("invalid value for listing filter {name}: {reason}")]
    Invalid {
        /// The filter.
        name: String,
        /// Why.
        reason: String,
    },
    /// A lower bound above its upper bound.
    #[error("invalid listing filter range: {low} is above {high}")]
    EmptyRange {
        /// The lower bound's filter.
        low: String,
        /// The upper bound's filter.
        high: String,
    },
}

#[derive(Debug)]
enum Kind {
    /// An array of value-list values.
    Values(Vec<&'static str>),
    /// One value-list value.
    Value(Vec<&'static str>),
    Number,
    Integer,
    Text(Option<regex::Regex>),
}

#[derive(Debug)]
struct Entry {
    name: String,
    kind: Kind,
    minimum: Option<f64>,
    op: FilterOp,
    column: String,
}

#[derive(Debug)]
struct Catalog {
    entries: Vec<Entry>,
}

static CATALOG: LazyLock<Result<Catalog, ListingFilterError>> =
    LazyLock::new(|| Catalog::parse(LISTING_FILTER_CATALOG));

fn catalog() -> Result<&'static Catalog, ListingFilterError> {
    CATALOG.as_ref().map_err(Clone::clone)
}

fn malformed(reason: impl Into<String>) -> ListingFilterError {
    ListingFilterError::Catalog(reason.into())
}

/// The value list a `$ref` names: the Rust enum published under that name.
fn value_list(reference: &str) -> Result<Vec<&'static str>, ListingFilterError> {
    match reference.rsplit('/').next() {
        Some("ListingType") => Ok(ListingType::ALL.iter().map(|v| v.as_str()).collect()),
        Some("TransactionType") => Ok(TransactionType::ALL.iter().map(|v| v.as_str()).collect()),
        Some("LandUseType") => Ok(LandUseType::all().iter().map(|v| v.as_str()).collect()),
        _ => Err(malformed(format!("no value list for {reference}"))),
    }
}

fn reference_of(schema: &Value) -> Option<&str> {
    schema.get("$ref").and_then(Value::as_str).or_else(|| {
        schema
            .get("allOf")
            .and_then(Value::as_array)
            .and_then(|all| all.first())
            .and_then(|first| first.get("$ref"))
            .and_then(Value::as_str)
    })
}

impl Catalog {
    fn parse(source: &str) -> Result<Self, ListingFilterError> {
        let document: Value = serde_json::from_str(source).map_err(|e| malformed(e.to_string()))?;
        let properties = document
            .get("properties")
            .and_then(Value::as_object)
            .ok_or_else(|| malformed("no properties"))?;
        let entries = properties
            .iter()
            .map(|(name, schema)| Entry::from_schema(name, schema))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { entries })
    }

    fn entry(&self, name: &str) -> Result<&Entry, ListingFilterError> {
        self.entries
            .iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| ListingFilterError::Unknown(name.to_owned()))
    }
}

impl Entry {
    fn from_schema(name: &str, schema: &Value) -> Result<Self, ListingFilterError> {
        let filter = schema
            .get("x-filter")
            .ok_or_else(|| malformed(format!("{name} has no x-filter")))?;
        let op = match filter.get("op").and_then(Value::as_str) {
            Some("in") => FilterOp::In,
            Some("gte") => FilterOp::Gte,
            Some("lte") => FilterOp::Lte,
            Some("prefix") => FilterOp::Prefix,
            Some("eq") => FilterOp::Eq,
            other => return Err(malformed(format!("{name}: unknown op {other:?}"))),
        };
        let column = filter
            .get("column")
            .and_then(Value::as_str)
            .filter(|c| {
                c.starts_with(|f: char| f.is_ascii_lowercase())
                    && c.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            })
            .ok_or_else(|| malformed(format!("{name}: column must be a lowercase identifier")))?;
        let kind = match schema.get("type").and_then(Value::as_str) {
            Some("array") => {
                let items = schema
                    .get("items")
                    .and_then(reference_of)
                    .ok_or_else(|| malformed(format!("{name}: array items need a $ref")))?;
                Kind::Values(value_list(items)?)
            }
            Some("number") => Kind::Number,
            Some("integer") => Kind::Integer,
            Some("string") => Kind::Text(
                schema
                    .get("pattern")
                    .and_then(Value::as_str)
                    .map(regex::Regex::new)
                    .transpose()
                    .map_err(|e| malformed(format!("{name}: {e}")))?,
            ),
            None => Kind::Value(value_list(
                reference_of(schema).ok_or_else(|| malformed(format!("{name}: no type")))?,
            )?),
            Some(other) => return Err(malformed(format!("{name}: unsupported type {other}"))),
        };
        Ok(Self {
            name: name.to_owned(),
            kind,
            minimum: schema.get("minimum").and_then(Value::as_f64),
            op,
            column: column.to_owned(),
        })
    }

    fn invalid(&self, reason: impl Into<String>) -> ListingFilterError {
        ListingFilterError::Invalid {
            name: self.name.clone(),
            reason: reason.into(),
        }
    }

    fn at_least_minimum(&self, value: f64) -> Result<(), ListingFilterError> {
        match self.minimum {
            Some(minimum) if value < minimum => Err(self.invalid(format!("below {minimum}"))),
            _ => Ok(()),
        }
    }

    /// Parses one raw value (a comma-separated list for an array filter).
    fn parse(&self, raw: &str) -> Result<FilterValue, ListingFilterError> {
        let raw = raw.trim();
        let member = |values: &[&'static str], value: &str| {
            if values.contains(&value) {
                Ok(value.to_owned())
            } else {
                Err(self.invalid(format!("{value} is not one of {}", values.join(", "))))
            }
        };
        match &self.kind {
            Kind::Values(values) => raw
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| member(values, value))
                .collect::<Result<Vec<_>, _>>()
                .map(FilterValue::Texts),
            Kind::Value(values) => member(values, raw).map(FilterValue::Text),
            Kind::Number => {
                let value = raw
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| self.invalid("not a number"))?;
                self.at_least_minimum(value)?;
                Ok(FilterValue::Number(value))
            }
            Kind::Integer => {
                let value = raw
                    .parse::<i64>()
                    .map_err(|_| self.invalid("not an integer"))?;
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "compared with the catalog minimum"
                )]
                self.at_least_minimum(value as f64)?;
                Ok(FilterValue::Integer(value))
            }
            Kind::Text(pattern) => match pattern {
                Some(pattern) if !pattern.is_match(raw) => {
                    Err(self.invalid(format!("does not match {}", pattern.as_str())))
                }
                _ => Ok(FilterValue::Text(raw.to_owned())),
            },
        }
    }
}

impl FilterValue {
    #[expect(
        clippy::cast_precision_loss,
        reason = "range bounds are compared as numbers"
    )]
    const fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Integer(value) => Some(*value as f64),
            Self::Texts(_) | Self::Text(_) => None,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Texts(values) => Value::from(values.clone()),
            Self::Number(value) => Number::from_f64(*value).map_or(Value::Null, Value::Number),
            Self::Integer(value) => Value::from(*value),
            Self::Text(value) => Value::from(value.clone()),
        }
    }
}

/// A validated, normalized listing filter. Empty means every public active listing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListingFilter {
    values: BTreeMap<String, FilterValue>,
}

impl ListingFilter {
    /// Builds a filter from `(name, raw value)` pairs, as a query string carries them.
    ///
    /// An array filter's raw value is comma-separated; an empty raw value is no filter.
    ///
    /// # Errors
    ///
    /// Returns [`ListingFilterError`] when a name is not in the catalog, a value is refused, or a
    /// lower bound is above its upper bound.
    pub fn from_pairs<'a, I>(pairs: I) -> Result<Self, ListingFilterError>
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let catalog = catalog()?;
        let mut values = BTreeMap::new();
        for (name, raw) in pairs {
            if raw.trim().is_empty() {
                continue;
            }
            let entry = catalog.entry(name)?;
            let value = entry.parse(raw)?;
            match (values.get_mut(name), value) {
                (Some(FilterValue::Texts(seen)), FilterValue::Texts(more)) => seen.extend(more),
                (_, value) => {
                    values.insert(name.to_owned(), value);
                }
            }
        }
        Self::normalized(catalog, values)
    }

    /// Builds a filter from its JSON object (a request body or a stored registry row).
    ///
    /// # Errors
    ///
    /// Returns [`ListingFilterError`] as [`Self::from_pairs`] does, and when the JSON is not an
    /// object of strings, numbers and string arrays.
    pub fn from_json(value: &Value) -> Result<Self, ListingFilterError> {
        let object = value
            .as_object()
            .ok_or_else(|| ListingFilterError::Invalid {
                name: "filter".to_owned(),
                reason: "not a JSON object".to_owned(),
            })?;
        let mut pairs = Vec::with_capacity(object.len());
        for (name, value) in object {
            let raw = match value {
                Value::Null => continue,
                Value::String(text) => text.clone(),
                Value::Number(number) => number.to_string(),
                Value::Array(items) => items
                    .iter()
                    .map(|item| {
                        item.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                            ListingFilterError::Invalid {
                                name: name.clone(),
                                reason: "array items must be strings".to_owned(),
                            }
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?
                    .join(","),
                Value::Bool(_) | Value::Object(_) => {
                    return Err(ListingFilterError::Invalid {
                        name: name.clone(),
                        reason: "unsupported JSON value".to_owned(),
                    })
                }
            };
            pairs.push((name.as_str(), raw));
        }
        Self::from_pairs(pairs.iter().map(|(name, raw)| (*name, raw.as_str())))
    }

    fn normalized(
        catalog: &Catalog,
        mut values: BTreeMap<String, FilterValue>,
    ) -> Result<Self, ListingFilterError> {
        values.retain(|_, value| match value {
            FilterValue::Texts(texts) => {
                texts.sort();
                texts.dedup();
                !texts.is_empty()
            }
            _ => true,
        });
        for low in catalog.entries.iter().filter(|e| e.op == FilterOp::Gte) {
            for high in catalog
                .entries
                .iter()
                .filter(|e| e.op == FilterOp::Lte && e.column == low.column)
            {
                let bounds = (
                    values.get(&low.name).and_then(FilterValue::as_f64),
                    values.get(&high.name).and_then(FilterValue::as_f64),
                );
                if let (Some(min), Some(max)) = bounds {
                    if min > max {
                        return Err(ListingFilterError::EmptyRange {
                            low: low.name.clone(),
                            high: high.name.clone(),
                        });
                    }
                }
            }
        }
        Ok(Self { values })
    }

    /// Whether no filter is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The canonical JSON object: keys sorted, array values sorted and deduplicated.
    #[must_use]
    pub fn to_json(&self) -> Value {
        Value::Object(
            self.values
                .iter()
                .map(|(name, value)| (name.clone(), value.to_json()))
                .collect::<Map<_, _>>(),
        )
    }

    /// The stable identity of this filter: a cache key and the registry key.
    #[must_use]
    pub fn hash(&self) -> String {
        if self.is_empty() {
            return ALL_ACTIVE_LISTING_MARKER_FILTER_HASH.to_owned();
        }
        let digest = Sha256::digest(self.to_json().to_string().as_bytes());
        format!("{FILTER_HASH_PREFIX}{digest:x}")
    }

    /// Every set filter as the database applies it, in catalog order (by name).
    ///
    /// # Errors
    ///
    /// Returns [`ListingFilterError::Catalog`] when the catalog is malformed.
    pub fn clauses(&self) -> Result<Vec<FilterClause<'_>>, ListingFilterError> {
        let catalog = catalog()?;
        Ok(catalog
            .entries
            .iter()
            .filter_map(|entry| {
                self.values.get(&entry.name).map(|value| FilterClause {
                    column: entry.column.as_str(),
                    op: entry.op,
                    value,
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_catalog_parses_and_every_filter_has_a_column() {
        let catalog = catalog().expect("catalog");
        assert!(!catalog.entries.is_empty());
        for entry in &catalog.entries {
            assert!(!entry.column.is_empty(), "{}", entry.name);
        }
    }

    #[test]
    fn order_and_repeats_do_not_change_the_hash() {
        let first = ListingFilter::from_pairs([
            ("types", "warehouse,factory"),
            ("transactions", "sale,jeonse"),
            ("min_area_m2", "100"),
        ])
        .expect("first");
        let second = ListingFilter::from_pairs([
            ("min_area_m2", "100"),
            ("transactions", "jeonse"),
            ("types", "factory,warehouse,factory"),
            ("transactions", "sale"),
        ])
        .expect("second");
        assert_eq!(first, second);
        assert_eq!(first.hash(), second.hash());
        assert!(first.hash().starts_with(FILTER_HASH_PREFIX));
    }

    #[test]
    fn the_empty_filter_is_all_active() {
        let filter =
            ListingFilter::from_pairs([("types", ""), ("admin_code", " ")]).expect("empty");
        assert!(filter.is_empty());
        assert_eq!(filter.hash(), ALL_ACTIVE_LISTING_MARKER_FILTER_HASH);
    }

    #[test]
    fn json_and_query_pairs_are_the_same_filter() {
        let json = serde_json::json!({
            "types": ["factory"],
            "min_price_krw": 100_000_000,
            "max_price_krw": null,
            "admin_code": "99999",
            "land_use_type": "공장용지",
        });
        let from_json = ListingFilter::from_json(&json).expect("json");
        let from_pairs = ListingFilter::from_pairs([
            ("types", "factory"),
            ("min_price_krw", "100000000"),
            ("admin_code", "99999"),
            ("land_use_type", "공장용지"),
        ])
        .expect("pairs");
        assert_eq!(from_json, from_pairs);
        assert_eq!(
            ListingFilter::from_json(&from_json.to_json()).expect("again"),
            from_json
        );
    }

    #[test]
    fn the_catalog_refuses_what_it_does_not_declare() {
        assert!(matches!(
            ListingFilter::from_pairs([("color", "red")]),
            Err(ListingFilterError::Unknown(_))
        ));
        assert!(matches!(
            ListingFilter::from_pairs([("types", "castle")]),
            Err(ListingFilterError::Invalid { .. })
        ));
        assert!(matches!(
            ListingFilter::from_pairs([("admin_code", "123")]),
            Err(ListingFilterError::Invalid { .. })
        ));
        assert!(matches!(
            ListingFilter::from_pairs([("min_area_m2", "-1")]),
            Err(ListingFilterError::Invalid { .. })
        ));
        assert!(matches!(
            ListingFilter::from_pairs([("min_area_m2", "500"), ("max_area_m2", "100")]),
            Err(ListingFilterError::EmptyRange { .. })
        ));
    }

    #[test]
    fn clauses_follow_the_catalog() {
        let filter = ListingFilter::from_pairs([
            ("admin_code", "99999001"),
            ("types", "factory"),
            ("land_use_type", "공장용지"),
        ])
        .expect("filter");
        let clauses = filter.clauses().expect("clauses");
        let columns: Vec<_> = clauses.iter().map(|c| (c.column, c.op)).collect();
        assert_eq!(
            columns,
            vec![
                ("admin_code", FilterOp::Prefix),
                ("parcel_land_use_type", FilterOp::Eq),
                ("listing_type", FilterOp::In),
            ]
        );
    }
}
