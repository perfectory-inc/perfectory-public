//! What the landed lines tell of what need not be asked again, or not yet.

use std::collections::{btree_map::Entry, BTreeMap};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value as JsonValue;

use super::{asking::at, details::is_said, due::ymd, text, Court, PARTS};
use crate::{
    data_go_kr::kst_date,
    seen::{Lines, Seen},
};

type Items = anyhow::Result<BTreeMap<String, String>>;

/// The last read of a case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Known {
    /// The day in Korea of the run that read it.
    pub day: NaiveDate,
    /// What the list said of it then.
    pub print: String,
    /// The site closed it.
    pub closed: bool,
    /// The site did not answer: whether it is closed is as of the read before.
    pub failed: bool,
}

/// What the last answer of a case says of one of its properties.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Property {
    pub at: DateTime<Utc>,
    /// Its papers ([`papers`]).
    pub papers: String,
    /// The day of its next sale, or of the last one while that has no result.
    pub sale: Option<NaiveDate>,
}

/// The last 물건상세 of a property.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Detail {
    pub at: DateTime<Utc>,
    /// Its papers ([`papers`]) then.
    pub papers: String,
    /// The site did not answer: the papers are those of the read before.
    pub failed: bool,
}

const CLOSED: &str = "closed";
const OPEN: &str = "open";
const FAILED: &str = "failed";
/// Nothing is said.
const NONE: &str = "-";

/// How many parts the name of a case has, and that of a property.
const CASE: usize = 2;
const PROPERTY: usize = 3;

/// The words said of `key`, a name of `parts`, and when; none of another name, or of one never asked. An object's own
/// landing is an item too, and its name has no parts.
fn words<'a>(seen: &'a Seen, key: &str, parts: usize) -> Option<(Vec<&'a str>, DateTime<Utc>)> {
    (key.split(PARTS).count() == parts).then_some(())?;
    Some((seen.get(key)?.split(' ').collect(), seen.when(key)?))
}

impl Known {
    /// What `cases` holds of the case `key`.
    pub fn of(cases: &Seen, key: &str) -> Option<Self> {
        let (words, at) = words(cases, key, CASE)?;
        Some(Self {
            day: kst_date(at),
            print: words[0].to_owned(),
            closed: words.get(1) == Some(&CLOSED),
            failed: words.last() == Some(&FAILED),
        })
    }
}

impl Property {
    /// What `cases` holds of the property `key`.
    pub fn of(cases: &Seen, key: &str) -> Option<Self> {
        let (words, at) = words(cases, key, PROPERTY)?;
        let sale = words.get(1)?;
        Some(Self {
            at,
            papers: words[0].to_owned(),
            sale: NaiveDate::parse_from_str(sale, "%Y%m%d").ok(),
        })
    }
}

impl Detail {
    /// What `details` holds of the property `key`.
    pub fn of(details: &Seen, key: &str) -> Option<Self> {
        let (words, at) = words(details, key, PROPERTY)?;
        Some(Self {
            at,
            papers: words[0].to_owned(),
            failed: words.last() == Some(&FAILED),
        })
    }
}

/// The parts of a key a request names.
fn asked<'a>(request: &JsonValue, fields: impl IntoIterator<Item = &'a String>) -> Option<String> {
    let parts: Option<Vec<_>> = fields
        .into_iter()
        .map(|field| text(&request[field.as_str()]))
        .collect();
    Some(parts?.join(&PARTS.to_string()))
}

/// The payload of a line whose read ended well.
fn payload(line: &JsonValue) -> Option<JsonValue> {
    let mut body: JsonValue = serde_json::from_str(line["body"].as_str()?).ok()?;
    Some(body["data"].take())
}

/// The payload of a property's or a case's line; none when the site did not answer it.
fn read(line: &JsonValue) -> Option<JsonValue> {
    (line["read_outcome"] == "read").then(|| payload(line).unwrap_or_default())
}

/// The word `at` of what was last told of `key`, by the lines before it or by an earlier object.
fn before<'a>(
    told: &'a BTreeMap<String, String>,
    seen: &'a Seen,
    key: &str,
    at: usize,
) -> Option<&'a str> {
    let told = told.get(key).map(String::as_str).or_else(|| seen.get(key));
    told?.split(' ').nth(at)
}

/// The papers of a property as a 사건상세 and a 물건상세 both name them: its 매각물건명세서 and its appraisal. What a 물건상세
/// alone holds is written anew with one of them.
fn papers(property: &JsonValue) -> String {
    let word = |field: &str| text(&property[field]).unwrap_or_else(|| NONE.to_owned());
    format!("{}/{}", word("dspslGdsSpcfcEcdocId"), word("aeeEvlAmt"))
}

/// Each property asked, and its papers.
pub fn details(seen: &Seen, lines: Lines<'_>) -> Items {
    let court = Court::compiled()?;
    let detail = &court.item_detail;
    let mut told = BTreeMap::new();
    for line in lines {
        let line = line?;
        let request = &line["request"][&detail.request_object];
        let Some(key) = asked(request, detail.key_fields.keys()) else {
            continue;
        };
        let data = read(&line).unwrap_or_default();
        let result = at(&data, &detail.result_pointer).filter(|result| is_said(result));
        let now = result.map_or_else(
            || format!("{} {FAILED}", before(&told, seen, &key, 0).unwrap_or(NONE)),
            |result| papers(&result["dspslGdsDxdyInfo"]),
        );
        told.insert(key, now);
    }
    Ok(told)
}

/// Each case asked and whether it was closed, and of each property its answer lists the papers and the sale without a result.
pub fn cases(seen: &Seen, lines: Lines<'_>) -> Items {
    let court = Court::compiled()?;
    let (documents, open) = (&court.case_documents, &court.site()?.open_case_code);
    let object = &documents.case_detail()?.request_object;
    let mut told = BTreeMap::new();
    for line in lines {
        let line = line?;
        let Some(case) = asked(&line["request"][object], &documents.key_fields) else {
            continue;
        };
        let print = text(&line["list_fingerprint"]).unwrap_or_else(|| NONE.to_owned());
        let Some(data) = read(&line) else {
            let state = before(&told, seen, &case, 1).unwrap_or(OPEN);
            let now = format!("{print} {state} {FAILED}");
            told.insert(case, now);
            continue;
        };
        let ended = text(&data["dma_csBasInf"]["ultmtDvsCd"]).is_some_and(|how| how != *open);
        for property in properties(&data) {
            let Some(order) = text(&property["dspslGdsSeq"]) else {
                continue;
            };
            let sale = ymd(&property["dspslDxdyYmd"])
                .filter(|day| !ended && !has_result(&data, &order, *day));
            let sale = sale.map_or_else(|| NONE.to_owned(), |day| day.format("%Y%m%d").to_string());
            let name = format!("{case}{PARTS}{order}");
            told.insert(name, format!("{} {sale}", papers(property)));
        }
        told.insert(
            case,
            format!("{print} {}", if ended { CLOSED } else { OPEN }),
        );
    }
    Ok(told)
}

/// The rows of a 사건상세 for its properties: one for each lot of each, that say the same of the property.
fn properties(data: &JsonValue) -> impl Iterator<Item = &JsonValue> {
    let rows = data["dlt_dspslGdsDspslObjctLst"].as_array();
    rows.into_iter().flatten()
}

/// The rows of `line`, a 사건상세, for its properties; none when the site did not answer it.
pub fn properties_of(line: &JsonValue) -> Vec<JsonValue> {
    read(line).map_or_else(Vec::new, |data| properties(&data).cloned().collect())
}

/// Whether a 사건상세 says how the sale of a property on `day` ended. It gives the last day held of each kind; 01 is a sale.
fn has_result(data: &JsonValue, order: &str, day: NaiveDate) -> bool {
    let held = data["dlt_rletCsGdsDtsDxdyInf"].as_array();
    held.into_iter().flatten().any(|held| {
        text(&held["dspslGdsSeq"]).as_deref() == Some(order)
            && held["auctnDxdyKndCd"] == "01"
            && ymd(&held["dxdyYmd"]) == Some(day)
            && text(&held["auctnDxdyRsltCd"]).is_some()
    })
}

/// The property a row of the sale results names, and the day of that sale (`YYYYMMDD`).
pub fn result_of(row: &JsonValue) -> Option<(String, String)> {
    let property: Option<Vec<_>> = ["boCd", "saNo", "maemulSer"]
        .iter()
        .map(|field| text(&row[*field]))
        .collect();
    let sale = ymd(&row["maeGiil"])?;
    Some((
        property?.join(&PARTS.to_string()),
        sale.format("%Y%m%d").to_string(),
    ))
}

/// The day of each property's last sale that has a result.
pub fn sale_results(seen: &Seen, lines: Lines<'_>) -> Items {
    let mut told: BTreeMap<String, String> = BTreeMap::new();
    for line in lines {
        let Some(mut data) = payload(&line?) else {
            continue;
        };
        let JsonValue::Array(rows) = data["dlt_srchResult"].take() else {
            continue;
        };
        for (property, sale) in rows.iter().filter_map(result_of) {
            if seen.get(&property).is_some_and(|known| *known >= *sale) {
                continue;
            }
            match told.entry(property) {
                Entry::Vacant(first) => {
                    first.insert(sale);
                }
                Entry::Occupied(mut known) if *known.get() < sale => {
                    known.insert(sale);
                }
                Entry::Occupied(_) => {}
            }
        }
    }
    Ok(told)
}

/// The versions of a 매각물건명세서 that are stored, or gone: any other outcome is asked again.
pub fn specifications(_: &Seen, lines: Lines<'_>) -> Items {
    let mut told = BTreeMap::new();
    for line in lines {
        let line = line?;
        let Some(outcome @ ("stored" | "gone")) = line["outcome"].as_str() else {
            continue;
        };
        let parts: Option<Vec<_>> = ["court_office_code", "case_no", "item_seq", "document_id"]
            .iter()
            .map(|field| text(&line["request"][*field]))
            .collect();
        if let Some(parts) = parts {
            told.insert(parts.join(&PARTS.to_string()), outcome.to_owned());
        }
    }
    Ok(told)
}

/// The cases whose 물건 list came with a property in it, and how many.
pub fn dividends(_: &Seen, lines: Lines<'_>) -> Items {
    let court = Court::compiled()?;
    let notices = &court.dividend_notices;
    let mut told = BTreeMap::new();
    for line in lines {
        let line = line?;
        if line["operation"] != notices.objects_operation.as_str() {
            continue;
        }
        let data = payload(&line).unwrap_or_default();
        let listed = at(&data, &notices.objects_pointer)
            .and_then(JsonValue::as_array)
            .map_or(0, Vec::len);
        let case = notices.case_of(&line["request"][&notices.objects_request_object]);
        if let (Some(case), 1..) = (case, listed) {
            told.insert(case, listed.to_string());
        }
    }
    Ok(told)
}
