//! What the landed lines tell of what need not be asked again, or not yet.

use std::{
    collections::{btree_map::Entry, BTreeMap},
    fmt,
};

use chrono::NaiveDate;
use serde_json::Value as JsonValue;

use super::{asking::at, due::ymd, text, Court, PARTS};
use crate::{data_go_kr::kst_date, seen::Seen};

type Lines<'a> = &'a mut dyn Iterator<Item = anyhow::Result<JsonValue>>;
type Items = anyhow::Result<BTreeMap<String, String>>;

/// How far a property or a case had come.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// The site closed the case.
    Closed,
    /// The first day of its schedule that has no result.
    Sale(NaiveDate),
    /// Neither: nothing is known to come.
    Open,
}

/// The last read of a property or a case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Known {
    /// The day in Korea of the run that read it.
    pub day: NaiveDate,
    /// What the list said of it then.
    pub print: String,
    pub state: State,
    /// The site did not answer it: the state is the one before.
    pub failed: bool,
}

const CLOSED: &str = "closed";
const OPEN: &str = "open";
const FAILED: &str = "failed";

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str(CLOSED),
            Self::Sale(day) => write!(f, "{}", day.format("%Y%m%d")),
            Self::Open => f.write_str(OPEN),
        }
    }
}

impl State {
    fn of(word: &str) -> Self {
        match (word, NaiveDate::parse_from_str(word, "%Y%m%d")) {
            (CLOSED, _) => Self::Closed,
            (_, Ok(day)) => Self::Sale(day),
            _ => Self::Open,
        }
    }
}

impl Known {
    /// What `seen` holds of `key`; none when it was never asked.
    pub fn of(seen: &Seen, key: &str) -> Option<Self> {
        // An object's own landing is an item too, and its name is no key.
        key.contains(PARTS).then_some(())?;
        let told = seen.get(key)?;
        let day = kst_date(seen.when(key)?);
        Some(Self::read(told, day))
    }

    fn read(told: &str, day: NaiveDate) -> Self {
        let mut words = told.split(' ');
        Self {
            day,
            print: words.next().unwrap_or_default().to_owned(),
            state: State::of(words.next().unwrap_or_default()),
            failed: words.next() == Some(FAILED),
        }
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

/// The last read of each key, `state` telling how far an answer says it had come.
fn reads(
    seen: &Seen,
    lines: Lines<'_>,
    key: impl Fn(&JsonValue) -> Option<String>,
    state: impl Fn(&JsonValue) -> State,
) -> Items {
    let mut told = BTreeMap::new();
    for line in lines {
        let line = line?;
        let Some(key) = key(&line["request"]) else {
            continue;
        };
        let print = text(&line["list_fingerprint"]).unwrap_or_else(|| "-".to_owned());
        let now = if line["read_outcome"] == "read" {
            let state = payload(&line).map_or(State::Open, |data| state(&data));
            format!("{print} {state}")
        } else {
            let before = told
                .get(&key)
                .map(String::as_str)
                .or_else(|| seen.get(&key));
            let before = before.and_then(|told| told.split(' ').nth(1));
            format!("{print} {} {FAILED}", before.unwrap_or(OPEN))
        };
        told.insert(key, now);
    }
    Ok(told)
}

/// Each property asked, and how far it had come.
pub fn details(seen: &Seen, lines: Lines<'_>) -> Items {
    let court = Court::compiled()?;
    let (detail, open) = (&court.item_detail, &court.site()?.open_case_code);
    let state = |data: &JsonValue| {
        let Some(result) = at(data, &detail.result_pointer) else {
            return State::Open;
        };
        if closed(&result["csBaseInfo"], open) {
            return State::Closed;
        }
        let schedule = result["gdsDspslDxdyLst"].as_array();
        schedule
            .into_iter()
            .flatten()
            .filter(|day| text(&day["auctnDxdyRsltCd"]).is_none())
            .filter_map(|day| ymd(&day["dxdyYmd"]))
            .min()
            .map_or(State::Open, State::Sale)
    };
    let key =
        |request: &JsonValue| asked(&request[&detail.request_object], detail.key_fields.keys());
    reads(seen, lines, key, state)
}

/// Each case asked, and whether it was closed.
pub fn cases(seen: &Seen, lines: Lines<'_>) -> Items {
    let court = Court::compiled()?;
    let (documents, open) = (&court.case_documents, &court.site()?.open_case_code);
    let object = &documents.case_detail()?.request_object;
    let state = |data: &JsonValue| {
        if closed(&data["dma_csBasInf"], open) {
            State::Closed
        } else {
            State::Open
        }
    };
    let key = |request: &JsonValue| asked(&request[object], &documents.key_fields);
    reads(seen, lines, key, state)
}

fn closed(case: &JsonValue, open: &str) -> bool {
    text(&case["ultmtDvsCd"]).is_some_and(|how| how != open)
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
