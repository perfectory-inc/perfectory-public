//! The list's and the map's filter: CQL2 in its JSON encoding, over the listing's own properties and its land's.
//!
//! Basic CQL2 and `in`. The listing's properties are those the contract marks `x-listing.filter`, the land's those of
//! the filter catalog's `places` section, each read from the column [`crate::place::values`] keeps it in. `like` is
//! taken by a prefix property alone, as digits and a final `%`. The store judges a filter, its values all bound.
//!
//! The Rust CQL2 libraries do not fit: `cql2` turns on `serde_json`'s `preserve_order` for the whole workspace (its JSON
//! key order) and `ogc-cql2` needs the GEOS and PROJ C libraries.

use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context as _};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};

/// The one filter catalog: its `places` section declares the land's properties.
const CATALOG: &str = include_str!("../../../../config/filter-catalog.contract.json");

/// What a property holds, and so what it is asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Number,
    Flag,
    Text,
    /// Several codes: one of them is enough.
    Codes,
    /// A month as a number, asked for as `"YYYYMM"`.
    Month,
    /// A code asked for by its first digits.
    Prefix,
}

/// What a filter names: how it is read of `l`, a row of `listing.listing`, and what it holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Property {
    sql: String,
    kind: Kind,
}

/// Every property a filter may name.
#[derive(Debug)]
pub struct Properties(BTreeMap<String, Property>);

impl Properties {
    /// The properties of `contract` (`config/listing.contract.json`) and of the filter catalog.
    ///
    /// # Errors
    /// Either declares no properties, one of the land's is kept in no column, or both declare one name.
    pub fn declared(contract: &Value) -> anyhow::Result<Self> {
        let mut named = BTreeMap::new();
        let own = contract["properties"]
            .as_object()
            .context("config/listing.contract.json has no properties")?;
        let computed = contract["x-listing"]["computed"].as_object();
        for (name, property) in own.iter().chain(computed.into_iter().flatten()) {
            if property["x-listing"]["filter"].is_null() {
                continue;
            }
            let (kind, cast) = match property["type"].as_str() {
                Some("integer" | "number") => (Kind::Number, "::float8"),
                Some("boolean") => (Kind::Flag, "::boolean"),
                _ => (Kind::Text, ""),
            };
            // Read of the public documents with the land's values, and no field of the listing's.
            let sql = if ["floor_area_m2", "enclosing_complex_id"].contains(&name.as_str()) {
                format!("l.{name}")
            } else {
                format!("(l.filterable->>'{name}'){cast}")
            };
            named.insert(name.clone(), Property { sql, kind });
        }
        let catalog: Value =
            serde_json::from_str(CATALOG).context("the filter catalog is not JSON")?;
        let lands = catalog["places"]["properties"]
            .as_object()
            .context("the filter catalog's places section has no properties")?;
        for name in lands.keys() {
            let (column, kind) = match name.as_str() {
                "admin_code" => ("pnu", Kind::Prefix),
                "jimok" => ("land_category_codes", Kind::Codes),
                "area_m2" => ("area_m2", Kind::Number),
                "zone_code" => ("zone_codes", Kind::Codes),
                "price_per_m2" => ("price_per_m2", Kind::Number),
                "last_trade_ym" => ("last_trade_month", Kind::Month),
                "has_building" => ("has_building", Kind::Flag),
                _ => bail!("no listing keeps the filter catalog's {name}"),
            };
            let sql = format!("l.{column}");
            let twice = named.insert(name.clone(), Property { sql, kind });
            ensure!(
                twice.is_none(),
                "{name} is the listing's property and its land's"
            );
        }
        Ok(Self(named))
    }

    fn named(&self, value: &Value) -> Result<&Property, String> {
        let name = value["property"]
            .as_str()
            .ok_or("첫 값은 {\"property\": 이름} 입니다.")?;
        self.0
            .get(name)
            .ok_or_else(|| format!("{name} 으로는 거를 수 없습니다."))
    }
}

/// A value a property is compared with.
#[derive(Clone, Debug, PartialEq)]
pub enum Than {
    /// A number.
    Number(f64),
    /// A month, `YYYYMM`.
    Month(i32),
    /// True or false.
    Flag(bool),
}

/// A filter that reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// Every one holds.
    And(Vec<Self>),
    /// One holds.
    Or(Vec<Self>),
    /// It does not hold.
    Not(Box<Self>),
    /// The property is so to the value: `=`, `<>`, `<`, `<=`, `>` or `>=`.
    Compare(Property, &'static str, Than),
    /// The property is one of these, or has one of them.
    In(Property, Vec<String>),
    /// The listing does not say the property.
    IsNull(Property),
    /// The property starts with these digits.
    StartsWith(Property, String),
}

impl Filter {
    /// `text`, CQL2-JSON naming `properties` alone.
    ///
    /// # Errors
    /// It does not read: why, for the one who sent it.
    pub fn parse(text: &str, properties: &Properties) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|_| "filter 가 JSON 이 아닙니다.".to_owned())?;
        expression(&value, properties)
    }

    /// Adds this filter as a condition on `l`. It is true of a listing the filter is true of and of no other: one that
    /// does not say a property makes SQL's unknown, `not` or no `not`.
    pub fn condition(&self, sql: &mut QueryBuilder<Postgres>) {
        match self {
            Self::And(all) => joined(all, " AND ", sql),
            Self::Or(any) => joined(any, " OR ", sql),
            Self::Not(filter) => {
                sql.push("(NOT ");
                filter.condition(sql);
                sql.push(")");
            }
            Self::Compare(property, by, than) => {
                sql.push(format!("({} {by} ", property.sql));
                match than {
                    Than::Number(number) => sql.push_bind(*number),
                    Than::Month(month) => sql.push_bind(*month),
                    Than::Flag(flag) => sql.push_bind(*flag),
                };
                sql.push(")");
            }
            Self::In(property, values) => {
                sql.push(format!("({} ", property.sql));
                if property.kind == Kind::Codes {
                    sql.push("&& ").push_bind(values.clone()).push(")");
                } else {
                    sql.push("= ANY(").push_bind(values.clone()).push("))");
                }
            }
            Self::IsNull(property) => {
                sql.push(format!("({} IS NULL)", property.sql));
            }
            Self::StartsWith(property, digits) => {
                sql.push(format!("starts_with({}, ", property.sql))
                    .push_bind(digits.clone())
                    .push(")");
            }
        }
    }
}

fn joined(filters: &[Filter], by: &str, sql: &mut QueryBuilder<Postgres>) {
    for (at, filter) in filters.iter().enumerate() {
        sql.push(if at == 0 { "(" } else { by });
        filter.condition(sql);
    }
    sql.push(")");
}

/// One CQL2-JSON expression.
fn expression(value: &Value, properties: &Properties) -> Result<Filter, String> {
    let op = value["op"]
        .as_str()
        .ok_or("filter 는 {\"op\": …, \"args\": […]} 입니다.")?;
    let args = value["args"]
        .as_array()
        .ok_or_else(|| format!("{op} 에 args 가 없습니다."))?;
    let by = match (op, args.as_slice()) {
        ("and" | "or", args) if args.len() >= 2 => {
            let all = args
                .iter()
                .map(|arg| expression(arg, properties))
                .collect::<Result<_, _>>()?;
            return Ok(if op == "and" {
                Filter::And(all)
            } else {
                Filter::Or(all)
            });
        }
        ("not", [inner]) => return Ok(Filter::Not(Box::new(expression(inner, properties)?))),
        ("isNull", [property]) => return Ok(Filter::IsNull(properties.named(property)?.clone())),
        ("in", [property, Value::Array(values)]) => {
            return one_of(properties.named(property)?, values)
        }
        ("like", [property, Value::String(pattern)]) => {
            let property = properties.named(property)?;
            let digits = pattern.strip_suffix('%').filter(|digits| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            });
            return match digits {
                Some(digits) if property.kind == Kind::Prefix => {
                    Ok(Filter::StartsWith(property.clone(), digits.to_owned()))
                }
                _ => Err("like 는 앞자리로 찾는 칸에 숫자와 끝의 % 로만 씁니다.".to_owned()),
            };
        }
        ("=", _) => "=",
        ("<>", _) => "<>",
        ("<", _) => "<",
        ("<=", _) => "<=",
        (">", _) => ">",
        (">=", _) => ">=",
        _ => {
            return Err(format!(
                "{op} 은 쓸 수 없는 연산이거나 args 가 맞지 않습니다."
            ))
        }
    };
    let [property, value] = args.as_slice() else {
        return Err(format!("{op} 은 칸 하나와 값 하나를 받습니다."));
    };
    let property = properties.named(property)?;
    let than = match (property.kind, value) {
        (Kind::Text | Kind::Codes, _) if by == "=" => {
            return one_of(property, std::slice::from_ref(value))
        }
        (Kind::Text | Kind::Codes, _) if by == "<>" => {
            let one = one_of(property, std::slice::from_ref(value))?;
            return Ok(Filter::Not(Box::new(one)));
        }
        (Kind::Number, value) => value.as_f64().map(Than::Number),
        (Kind::Flag, Value::Bool(flag)) if matches!(by, "=" | "<>") => Some(Than::Flag(*flag)),
        (Kind::Month, Value::String(month)) if month.len() == 6 => {
            month.parse().ok().map(Than::Month)
        }
        _ => None,
    };
    than.map(|than| Filter::Compare(property.clone(), by, than))
        .ok_or_else(|| format!("{value} 는 그 칸에 {op} 로 견줄 값이 아닙니다."))
}

fn one_of(property: &Property, values: &[Value]) -> Result<Filter, String> {
    let texts: Option<Vec<String>> = values
        .iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect();
    match (property.kind, texts) {
        (Kind::Text | Kind::Codes, Some(texts)) => Ok(Filter::In(property.clone(), texts)),
        _ => Err("in 은 코드로 고르는 칸에 글자의 목록으로만 씁니다.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use sqlx::{Execute as _, QueryBuilder};

    use super::{Filter, Properties};

    fn sql(filter: &Value) -> Result<String, String> {
        let contract = crate::fields::schema().map_err(|error| error.to_string())?;
        let properties = Properties::declared(&contract).map_err(|error| error.to_string())?;
        let mut sql = QueryBuilder::new("");
        Filter::parse(&filter.to_string(), &properties)?.condition(&mut sql);
        Ok(sql.build().sql().as_str().to_owned())
    }

    #[test]
    fn a_filter_is_a_condition_on_the_listings_own_columns() {
        let filter = json!({ "op": "and", "args": [
            { "op": "in", "args": [{ "property": "category" }, ["factory", "warehouse"]] },
            { "op": "<=", "args": [{ "property": "sale_price_krw" }, 500_000_000] },
            { "op": "=", "args": [{ "property": "price_negotiable" }, true] },
            { "op": "=", "args": [{ "property": "form" }, "unit_or_part"] },
            { "op": "in", "args": [{ "property": "jimok" }, ["08"]] },
            { "op": "not", "args": [{ "op": "isNull", "args": [{ "property": "area_m2" }] }] },
            { "op": ">", "args": [{ "property": "floor_area_m2" }, 330] },
            { "op": ">=", "args": [{ "property": "last_trade_ym" }, "202601"] },
            { "op": "like", "args": [{ "property": "admin_code" }, "99999%"] },
        ]});
        assert_eq!(
            sql(&filter).as_deref(),
            Ok("(((l.filterable->>'category') = ANY($1)) \
                AND ((l.filterable->>'sale_price_krw')::float8 <= $2) \
                AND ((l.filterable->>'price_negotiable')::boolean = $3) \
                AND ((l.filterable->>'form') = ANY($4)) AND (l.land_category_codes && $5) \
                AND (NOT (l.area_m2 IS NULL)) AND (l.floor_area_m2 > $6) AND (l.last_trade_month >= $7) \
                AND starts_with(l.pnu, $8))")
        );
    }

    #[test]
    fn what_does_not_read_is_refused() {
        for filter in [
            json!({ "op": "=", "args": [{ "property": "owner_member_id" }, "x"] }),
            json!({ "op": "<", "args": [{ "property": "category" }, "factory"] }),
            json!({ "op": "=", "args": [{ "property": "area_m2" }, "1 OR 1=1"] }),
            json!({ "op": ">", "args": [{ "property": "has_building" }, true] }),
            json!({ "op": "=", "args": [{ "property": "last_trade_ym" }, "2026"] }),
            json!({ "op": "like", "args": [{ "property": "category" }, "1%"] }),
            json!({ "op": "like", "args": [{ "property": "admin_code" }, "%"] }),
            json!({ "op": "and", "args": [] }),
            json!({ "op": "s_intersects", "args": [] }),
            json!("category"),
        ] {
            assert!(sql(&filter).is_err(), "{filter}");
        }
    }
}
