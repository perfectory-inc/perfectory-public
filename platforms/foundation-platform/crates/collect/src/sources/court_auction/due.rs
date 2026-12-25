//! Which properties and cases a run asks: those the list shows that are due, and those that left it with their end
//! still to come.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use collection_domain::court_auction::{due as is_due, fingerprint, CaseView, RecrawlRule};
use foundation_shared_kernel::Sha256Hex;
use serde_json::{json, Value as JsonValue};

use super::{
    details::ItemDetail,
    text,
    told::{result_of, Known, State},
    Court, Outs, Site, PARTS,
};
use crate::{data_go_kr::kst_date, seen::Seen};

/// A property or a case, as the list shows it or as it was last read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listed {
    /// Its parts, in the order a request names them, joined by [`PARTS`].
    pub key: String,
    pub sale_date: Option<NaiveDate>,
    pub status_code: String,
    /// What the list says of it, hashed.
    pub print: String,
}

/// The day `YYYYMMDD` names.
pub fn ymd(value: &JsonValue) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&text(value)?, "%Y%m%d").ok()
}

/// The rows of a list's page, by its line.
pub fn rows_of(line: &str) -> Vec<JsonValue> {
    let rows = || {
        let line: JsonValue = serde_json::from_str(line).ok()?;
        (line["http_status"] == json!(200)).then_some(())?;
        let mut body: JsonValue = serde_json::from_str(line["body"].as_str()?).ok()?;
        match body.pointer_mut("/data/dlt_srchResult")?.take() {
            JsonValue::Array(rows) => Some(rows),
            _ => None,
        }
    };
    rows().unwrap_or_default()
}

/// The properties in progress, one per key, the later answer winning (as the Silver load reads them).
pub fn listed(lines: &[String], detail: &ItemDetail, changed_by: &[String]) -> Vec<Listed> {
    let mut found = BTreeMap::new();
    for row in lines.iter().flat_map(|line| rows_of(line)) {
        if text(&row[&detail.in_progress_field]).as_ref() != Some(&detail.in_progress_value) {
            continue;
        }
        let key: Option<Vec<_>> = detail
            .key_fields
            .values()
            .map(|field| text(&row[field]))
            .collect();
        let Some(key) = key else {
            continue;
        };
        let key = key.join(&PARTS.to_string());
        let property = Listed {
            key: key.clone(),
            sale_date: ymd(&row[&detail.sale_date_field]),
            status_code: text(&row[&detail.status_field]).unwrap_or_default(),
            print: String::from(fingerprint(&row, changed_by)),
        };
        found.insert(key, property);
    }
    found.into_values().collect()
}

/// The case of a property.
fn case_of(property: &str) -> Option<&str> {
    property.rsplit_once(PARTS).map(|(case, _)| case)
}

/// The cases of `properties`: each with its soonest sale date, and the hash of its properties' prints, so that a property's
/// change is the case's.
pub fn cases_of(properties: &[Listed]) -> Vec<Listed> {
    let mut found: BTreeMap<&str, (Listed, String)> = BTreeMap::new();
    for property in properties {
        let Some(key) = case_of(&property.key) else {
            continue;
        };
        let (case, prints) = found.entry(key).or_insert_with(|| {
            let case = Listed {
                key: key.to_owned(),
                status_code: property.status_code.clone(),
                ..Listed::default()
            };
            (case, String::new())
        });
        case.sale_date = [case.sale_date, property.sale_date]
            .into_iter()
            .flatten()
            .min();
        for part in [&property.key, "=", &property.print, "\n"] {
            prints.push_str(part);
        }
    }
    found
        .into_values()
        .map(|(case, prints)| Listed {
            print: String::from(Sha256Hex::of(prints.as_bytes())),
            ..case
        })
        .collect()
}

/// What of `listed` is asked: never read first, then what is due, each soonest sale first (an undated one last). One whose
/// last read failed is asked again on the next day.
pub fn due(listed: Vec<Listed>, seen: &Seen, rule: &RecrawlRule, today: NaiveDate) -> Vec<Listed> {
    let mut due: Vec<_> = listed
        .into_iter()
        .filter_map(|one| {
            let known = Known::of(seen, &one.key);
            let view = CaseView {
                status_code: &one.status_code,
                sale_date: one.sale_date,
                last_read: known.as_ref().map(|known| known.day),
                row_changed: known.as_ref().is_some_and(|known| known.print != one.print),
            };
            let again = known
                .as_ref()
                .is_some_and(|known| known.failed && known.day < today);
            (again || is_due(rule, &view, today)).then_some((known.is_some(), one))
        })
        .collect();
    due.sort_by(|(read, one), (other_read, other)| {
        let order = |read: bool, one: &Listed| (read, one.sale_date.is_none(), one.sale_date);
        order(*read, one)
            .cmp(&order(*other_read, other))
            .then_with(|| one.key.cmp(&other.key))
    });
    due.into_iter().map(|(_, one)| one).collect()
}

/// What left the list with its end still to come.
#[derive(Debug, Default)]
pub struct Left {
    /// Properties whose last sale has no result yet, by that sale's day.
    pub properties: Vec<Listed>,
    /// Cases not closed.
    pub cases: Vec<Listed>,
}

impl Left {
    /// What is asked today of what `outs` knows and `listed` lacks; nothing when the list was not read `whole`.
    ///
    /// A property is asked every day of the days after its sale the site may name the result on, then as rarely as anything
    /// is; but not when the results of `result_lines`, or of an earlier run, already say how that sale ended.
    pub fn of(
        court: &Court,
        site: &Site,
        outs: &Outs<'_>,
        listed: &[Listed],
        whole: bool,
        result_lines: &[String],
        today: NaiveDate,
    ) -> anyhow::Result<Self> {
        let mut left = Self::default();
        let (Some(details), Some(cases), Some(results)) = (
            outs.known(&court.item_detail.dataset_slug),
            outs.known(&court.case_documents.case_detail()?.dataset_slug),
            outs.known(&court.sale_result_search.dataset_slug),
        ) else {
            return Ok(left);
        };
        if !whole {
            return Ok(left);
        }
        let ended: BTreeMap<_, _> = result_lines
            .iter()
            .flat_map(|line| rows_of(line))
            .filter_map(|row| result_of(&row))
            .collect();
        let rarely = |known: &Known| (today - known.day).num_days() >= site.recrawl.max_age_days;
        let open = |case: &str| {
            Known::of(&cases.seen, case).is_none_or(|known| known.state != State::Closed)
        };
        let is_listed = |key: &str| listed.binary_search_by(|one| one.key.as_str().cmp(key));
        for (key, _, at) in details.seen.items() {
            let Some(known) = Known::of(&details.seen, key) else {
                continue;
            };
            let State::Sale(sale) = known.state else {
                continue;
            };
            let result = ended
                .get(key)
                .map(String::as_str)
                .into_iter()
                .chain(results.seen.get(key))
                .max();
            let daily =
                (today - sale).num_days() <= site.result_within_days && kst_date(at) < today;
            if sale < today
                && (daily || rarely(&known))
                && is_listed(key).is_err()
                && result.is_none_or(|day| *day < *sale.format("%Y%m%d").to_string())
                && case_of(key).is_some_and(open)
            {
                left.properties.push(Listed {
                    key: key.to_owned(),
                    sale_date: Some(sale),
                    print: known.print,
                    ..Listed::default()
                });
            }
        }
        left.properties
            .sort_by(|one, other| (other.sale_date, &one.key).cmp(&(one.sale_date, &other.key)));
        let is_listed_case = |case: &str| {
            let properties = format!("{case}{PARTS}");
            let first = listed.partition_point(|one| one.key < properties);
            listed
                .get(first)
                .is_some_and(|one| one.key.starts_with(&properties))
        };
        for (key, _, _) in cases.seen.items() {
            let Some(known) = Known::of(&cases.seen, key) else {
                continue;
            };
            if known.state != State::Closed && rarely(&known) && !is_listed_case(key) {
                left.cases.push(Listed {
                    key: key.to_owned(),
                    print: known.print,
                    ..Listed::default()
                });
            }
        }
        Ok(left)
    }
}
