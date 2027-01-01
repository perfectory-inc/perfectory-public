//! Which properties and cases a run asks: those the list shows that are due, and those that left it with their end
//! still to come.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use collection_domain::court_auction::{due as is_due, fingerprint, CaseView, RecrawlRule};
use foundation_shared_kernel::Sha256Hex;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};

use super::{
    details::ItemDetail,
    text,
    told::{result_of, Detail, Known, Property},
    Court, Outs, Site, PARTS,
};
use crate::{data_go_kr::kst_date, seen::Seen};

/// A property or a case, as the list shows it or as it was last read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listed {
    /// Its parts, in the order a request names them, joined by [`PARTS`].
    pub key: String,
    pub sale_date: Option<NaiveDate>,
    /// The day the court ordered it sold again.
    pub resale_ordered: Option<NaiveDate>,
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
            resale_ordered: ymd(&row[&detail.resale_order_field]),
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

/// The cases of `listed` that are asked: never read first, then those due, each soonest sale first. One whose last read
/// failed is asked again on the next day.
pub fn cases(
    listed: Vec<Listed>,
    cases: &Seen,
    rule: &RecrawlRule,
    today: NaiveDate,
) -> Vec<Listed> {
    first_things_first(listed, |one| {
        let known = Known::of(cases, &one.key);
        let view = CaseView {
            status_code: &one.status_code,
            sale_date: one.sale_date,
            last_read: known.as_ref().map(|known| known.day),
            row_changed: known.as_ref().is_some_and(|known| known.print != one.print),
        };
        let again = known
            .as_ref()
            .is_some_and(|known| known.failed && known.day < today);
        (again || is_due(rule, &view, today)).then_some(known.is_some())
    })
}

/// The properties of `listed` whose 물건상세 is asked: never read first, then those whose case has since named another
/// 매각물건명세서 or another appraisal, or whose resale was ordered since (the buyer did not pay, and only it says so), each
/// soonest sale first. Its photos come with every answer, so nothing else asks it again: `cases` says the rest. One whose
/// last read failed is asked again on the next day.
pub fn details(
    listed: Vec<Listed>,
    details: &Seen,
    cases: Option<&Seen>,
    today: NaiveDate,
) -> Vec<Listed> {
    first_things_first(listed, |one| {
        let Some(read) = Detail::of(details, &one.key) else {
            return Some(false);
        };
        let day = kst_date(read.at);
        let told = cases.and_then(|cases| Property::of(cases, &one.key));
        let renewed = told.is_some_and(|told| told.at > read.at && told.papers != read.papers);
        let resold = one
            .resale_ordered
            .is_some_and(|ordered| day <= ordered && ordered <= today);
        (renewed || (day < today && (read.failed || resold))).then_some(true)
    })
}

/// Those of `listed` that `due` says are asked, by whether each was read before: those that were not come first, then the
/// soonest sale (an undated one last).
fn first_things_first(listed: Vec<Listed>, due: impl Fn(&Listed) -> Option<bool>) -> Vec<Listed> {
    let mut asked: Vec<_> = listed
        .into_iter()
        .filter_map(|one| Some((due(&one)?, one)))
        .collect();
    asked.sort_by(|(read, one), (other_read, other)| {
        let order = |read: bool, one: &Listed| (read, one.sale_date.is_none(), one.sale_date);
        order(*read, one)
            .cmp(&order(*other_read, other))
            .then_with(|| one.key.cmp(&other.key))
    });
    asked.into_iter().map(|(_, one)| one).collect()
}

/// What left the list with its end still to come.
#[derive(Debug, Default)]
pub struct Left {
    /// The cases asked for their 사건상세 alone.
    pub cases: Vec<Listed>,
    /// The properties of them whose last sale has no result yet, and the day of that sale.
    pub waiting: Vec<(String, NaiveDate)>,
}

/// Of the properties that waited for the result of one day's sale.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Results {
    /// Those whose case answered.
    pub asked: usize,
    /// Those of them whose sale it says the end of.
    pub came: usize,
}

impl Left {
    /// How many of the results waited for came with what `cases` was told `at` this run, by the day of the sale.
    pub fn results(&self, cases: &Seen, at: DateTime<Utc>) -> BTreeMap<NaiveDate, Results> {
        let mut results = BTreeMap::<_, Results>::new();
        for (property, sale) in &self.waiting {
            let told = Property::of(cases, property).filter(|told| told.at == at);
            if let Some(told) = told {
                let day = results.entry(*sale).or_default();
                day.asked += 1;
                day.came += usize::from(told.sale != Some(*sale));
            }
        }
        results
    }

    /// What is asked today of what `outs` knows and `listed` lacks; nothing when the list was not read `whole`.
    ///
    /// A case is asked once after a sale of its properties, on every day of those the site may name the result on, then as
    /// rarely as anything is, and so until it is closed; but not for a sale whose result the rows of `result_lines`, or of an
    /// earlier run, already told.
    pub fn of(
        court: &Court,
        site: &Site,
        outs: &Outs<'_>,
        listed: &[Listed],
        whole: bool,
        result_lines: &[String],
        today: NaiveDate,
    ) -> anyhow::Result<Self> {
        let (true, Some(cases), Some(results)) = (
            whole,
            outs.known(&court.case_documents.case_detail()?.dataset_slug),
            outs.known(&court.sale_result_search.dataset_slug),
        ) else {
            return Ok(Self::default());
        };
        let ended: BTreeMap<_, _> = result_lines
            .iter()
            .flat_map(|line| rows_of(line))
            .filter_map(|row| result_of(&row))
            .collect();
        let has_result = |property: &str, sale: NaiveDate| {
            let results = [
                ended.get(property).map(String::as_str),
                results.seen.get(property),
            ];
            let last = results.into_iter().flatten().max();
            last.is_some_and(|day| *day >= *sale.format("%Y%m%d").to_string())
        };
        let is_listed = |property: &str| {
            let found = listed.binary_search_by(|one| one.key.as_str().cmp(property));
            found.is_ok()
        };
        let is_listed_case = |case: &str| {
            let properties = format!("{case}{PARTS}");
            let first = listed.partition_point(|one| one.key < properties);
            listed
                .get(first)
                .is_some_and(|one| one.key.starts_with(&properties))
        };
        let rarely = |case: &Known| (today - case.day).num_days() >= site.recrawl.max_age_days;
        let mut waiting = Vec::new();
        let mut asked = BTreeMap::new();
        for (name, _, _) in cases.seen.items() {
            if let Some(case) = Known::of(&cases.seen, name) {
                if !case.closed && rarely(&case) && !is_listed_case(name) {
                    asked.insert(name, case.print);
                }
                continue;
            }
            let sale = Property::of(&cases.seen, name).and_then(|property| property.sale);
            let (Some(sale), Some(case)) = (sale, case_of(name)) else {
                continue;
            };
            let Some(read) = Known::of(&cases.seen, case).filter(|read| !read.closed) else {
                continue;
            };
            let daily = (today - sale).num_days() <= site.result_within_days && read.day < today;
            if sale < today
                && (read.day <= sale || daily || rarely(&read))
                && !is_listed(name)
                && !has_result(name, sale)
            {
                waiting.push((name.to_owned(), sale));
                asked.insert(case, read.print);
            }
        }
        let cases = asked.into_iter().map(|(case, print)| Listed {
            key: case.to_owned(),
            print,
            ..Listed::default()
        });
        Ok(Self {
            cases: cases.collect(),
            waiting,
        })
    }
}
