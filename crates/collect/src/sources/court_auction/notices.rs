//! What is read whole every run besides the lists: the 공통코드, the 매각공고, and the 배당요구종기공고 with the 물건 list of
//! each case it names for the first time.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike as _, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use super::{
    asking::{at, body, constant, sent_back, Answer, Asking, Question},
    text, PARTS,
};
use crate::seen::Seen;

/// The names the site's screens give the codes its answers carry.
#[derive(Clone, Debug, Deserialize)]
pub struct CommonCodes {
    pub dataset_slug: String,
    pub operation: String,
    path: String,
    pace_group: String,
    headers: BTreeMap<String, String>,
    request_field: String,
    result_pointer: String,
    groups: Vec<CodeGroup>,
}

/// One group of codes, and whose it is.
#[derive(Clone, Debug, Deserialize)]
struct CodeGroup {
    system: String,
    /// The system unless given.
    owner: Option<String>,
    group: String,
}

impl CommonCodes {
    /// The groups as the site's screen asks for them (`sccdo.js`): those of one system and owner joined by `&` after
    /// `system[-owner]-`, the owners by `,`, each in the order it first appears.
    fn asked(&self) -> String {
        let mut owners: Vec<(String, Vec<&str>)> = Vec::new();
        for group in &self.groups {
            let system = &group.system;
            let whose = match &group.owner {
                Some(owner) if owner != system => format!("{system}-{owner}"),
                _ => system.clone(),
            };
            match owners.iter_mut().find(|(known, _)| *known == whose) {
                Some((_, groups)) => groups.push(&group.group),
                None => owners.push((whose, vec![&group.group])),
            }
        }
        let owners = owners
            .iter()
            .map(|(whose, groups)| format!("{whose}-{}", groups.join("&")));
        owners.collect::<Vec<_>>().join(",")
    }
}

/// The codes as one run read them.
#[derive(Debug, Default)]
pub struct Codes {
    pub lines: Vec<String>,
    pub failure: Option<String>,
}

/// Asks for the codes.
///
/// # Errors
/// `source.yaml` has no such pace group.
pub async fn codes(
    codes: &CommonCodes,
    asking: &Asking<'_>,
    until: Instant,
) -> anyhow::Result<Codes> {
    let question = Question {
        operation: &codes.operation,
        path: &codes.path,
        headers: &codes.headers,
        pace_group: &codes.pace_group,
        body: json!({ codes.request_field.as_str(): codes.asked() }),
        print: None,
    };
    let Some(mut answer) = asking.ask(question, until).await? else {
        return Ok(Codes::default());
    };
    let pointer = &codes.result_pointer;
    answer.read = match answer.read {
        Ok((data, body)) if !at(&data, pointer).is_some_and(JsonValue::is_array) => {
            Err((format!("no list at {pointer}"), Some(body)))
        }
        read => read,
    };
    Ok(Codes {
        failure: answer.read.as_ref().err().map(|(why, _)| why.clone()),
        lines: vec![answer.into_line()],
    })
}

/// Every court's 매각공고 of this month and the next.
#[derive(Clone, Debug, Deserialize)]
pub struct SaleNotices {
    pub dataset_slug: String,
    pub operation: String,
    pace_group: String,
    courts_path: String,
    courts_operation: String,
    courts_pointer: String,
    court_field: String,
    list_path: String,
    list_headers: BTreeMap<String, String>,
    list_request_object: String,
    month_field: String,
    bid_kind_field: String,
    bid_kinds: Vec<String>,
    list_constants: BTreeMap<String, String>,
    rows_pointer: String,
    months_ahead: u32,
    detail_operation: String,
    detail_path: String,
    detail_headers: BTreeMap<String, String>,
    detail_request_object: String,
    /// The fields of a listed notice its detail is asked with.
    detail_fields: Vec<String>,
    at_once: usize,
}

impl SaleNotices {
    /// The months a run asks for (`YYYYMM`).
    fn months(&self, today: NaiveDate) -> Vec<String> {
        let first = today.with_day(1).unwrap_or(today);
        (0..=self.months_ahead)
            .filter_map(|ahead| first.checked_add_months(Months::new(ahead)))
            .map(|month| month.format("%Y%m").to_string())
            .collect()
    }

    fn list_body(&self, court: &str, bid_kind: &str, month: &str) -> JsonValue {
        let fields = [
            (&self.court_field, court),
            (&self.bid_kind_field, bid_kind),
            (&self.month_field, month),
        ];
        let fields = fields.map(|(field, value)| (field.clone(), json!(value)));
        body(
            &self.list_request_object,
            fields.into_iter().chain(constant(&self.list_constants)),
        )
    }
}

/// What one run read of the notices.
#[derive(Debug, Default, Serialize)]
pub struct Notices {
    #[serde(skip)]
    pub lines: Vec<String>,
    #[serde(skip)]
    pub courts: Vec<String>,
    asked: usize,
    failed: usize,
    /// The time ran out before these were asked.
    left: usize,
}

impl Notices {
    /// Adds the lines of `answers`, and returns the rows each lists at `pointer`.
    fn add(&mut self, answers: Vec<Option<Answer>>, pointer: &str) -> Vec<Vec<JsonValue>> {
        let mut listed = Vec::new();
        for answer in answers {
            let rows = match answer {
                Some(answer) => {
                    self.asked += 1;
                    self.failed += usize::from(answer.read.is_err());
                    let rows = answer.rows(pointer).to_vec();
                    self.lines.push(answer.into_line());
                    rows
                }
                None => {
                    self.left += 1;
                    Vec::new()
                }
            };
            listed.push(rows);
        }
        listed
    }
}

/// Reads the courts, each court's lists, then every listed notice.
///
/// # Errors
/// `source.yaml` has no such pace group.
pub async fn sale_notices(
    notices: &SaleNotices,
    asking: &Asking<'_>,
    today: NaiveDate,
    until: Instant,
) -> anyhow::Result<Notices> {
    let mut read = Notices::default();
    let none = BTreeMap::new();
    let courts = Question {
        operation: &notices.courts_operation,
        path: &notices.courts_path,
        headers: &none,
        pace_group: &notices.pace_group,
        body: json!({}),
        print: None,
    };
    let courts = asking.ask(courts, until).await?;
    read.courts = read
        .add(vec![courts], &notices.courts_pointer)
        .iter()
        .flatten()
        .filter_map(|court| text(&court[&notices.court_field]))
        .collect();
    let mut lists = Vec::new();
    for court in &read.courts {
        for bid_kind in &notices.bid_kinds {
            for month in notices.months(today) {
                lists.push(Question {
                    operation: &notices.operation,
                    path: &notices.list_path,
                    headers: &notices.list_headers,
                    pace_group: &notices.pace_group,
                    body: notices.list_body(court, bid_kind, &month),
                    print: None,
                });
            }
        }
    }
    let lists = asking.all(lists, notices.at_once, until).await?;
    let listed = read.add(lists, &notices.rows_pointer);
    let details = listed.iter().flatten().map(|row| Question {
        operation: &notices.detail_operation,
        path: &notices.detail_path,
        headers: &notices.detail_headers,
        pace_group: &notices.pace_group,
        body: body(
            &notices.detail_request_object,
            sent_back(row, &notices.detail_fields),
        ),
        print: None,
    });
    let details = asking
        .all(details.collect(), notices.at_once, until)
        .await?;
    read.add(details, "");
    Ok(read)
}

/// Every court department's 배당요구종기공고, a case a row.
#[derive(Clone, Debug, Deserialize)]
pub struct DividendNotices {
    pub dataset_slug: String,
    pub operation: String,
    pace_group: String,
    depts_operation: String,
    depts_path: String,
    depts_court_field: String,
    depts_pointer: String,
    dept_code_field: String,
    list_path: String,
    list_headers: BTreeMap<String, String>,
    list_request_object: String,
    list_court_field: String,
    list_dept_field: String,
    list_constants: BTreeMap<String, String>,
    rows_pointer: String,
    pub objects_operation: String,
    objects_path: String,
    objects_headers: BTreeMap<String, String>,
    pub objects_request_object: String,
    /// The fields of a listed case its 물건 list is asked with.
    objects_fields: Vec<String>,
    /// Those of them that name the case.
    pub case_fields: Vec<String>,
    pub objects_pointer: String,
    at_once: usize,
}

impl DividendNotices {
    fn list_body(&self, court: &str, dept: &str) -> JsonValue {
        let asked = [
            (self.list_court_field.clone(), json!(court)),
            (self.list_dept_field.clone(), json!(dept)),
        ];
        body(
            &self.list_request_object,
            constant(&self.list_constants).chain(asked),
        )
    }

    /// The case a listed row or a 물건 list's request names.
    pub fn case_of(&self, row: &JsonValue) -> Option<String> {
        let parts: Option<Vec<_>> = self
            .case_fields
            .iter()
            .map(|field| text(&row[field.as_str()]))
            .collect();
        Some(parts?.join(&PARTS.to_string()))
    }
}

/// Reads the departments of `courts`, each department's list, then the 물건 list of each listed case `seen` lacks; without
/// `seen` none, for nothing is asked blind.
///
/// # Errors
/// `source.yaml` has no such pace group.
pub async fn dividend_notices(
    notices: &DividendNotices,
    asking: &Asking<'_>,
    courts: &[String],
    seen: Option<&Seen>,
    until: Instant,
) -> anyhow::Result<Notices> {
    let mut read = Notices::default();
    let none = BTreeMap::new();
    let depts = courts.iter().map(|court| Question {
        operation: &notices.depts_operation,
        path: &notices.depts_path,
        headers: &none,
        pace_group: &notices.pace_group,
        body: json!({ notices.depts_court_field.as_str(): court }),
        print: None,
    });
    let depts = asking.all(depts.collect(), notices.at_once, until).await?;
    let depts = read.add(depts, &notices.depts_pointer);
    let mut lists = Vec::new();
    for (court, depts) in courts.iter().zip(&depts) {
        for dept in depts {
            if let Some(dept) = dept[&notices.dept_code_field].as_str() {
                lists.push(Question {
                    operation: &notices.operation,
                    path: &notices.list_path,
                    headers: &notices.list_headers,
                    pace_group: &notices.pace_group,
                    body: notices.list_body(court, dept),
                    print: None,
                });
            }
        }
    }
    let lists = asking.all(lists, notices.at_once, until).await?;
    let listed = read.add(lists, &notices.rows_pointer);
    let Some(seen) = seen else {
        return Ok(read);
    };
    let mut cases = BTreeSet::new();
    let objects = listed.iter().flatten().filter(|row| {
        let case = notices.case_of(row);
        case.is_some_and(|case| seen.get(&case).is_none() && cases.insert(case))
    });
    let objects = objects.map(|row| Question {
        operation: &notices.objects_operation,
        path: &notices.objects_path,
        headers: &notices.objects_headers,
        pace_group: &notices.pace_group,
        body: body(
            &notices.objects_request_object,
            sent_back(row, &notices.objects_fields),
        ),
        print: None,
    });
    let objects = asking
        .all(objects.collect(), notices.at_once, until)
        .await?;
    read.add(objects, "");
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::court_auction::Court;

    #[test]
    fn the_screens_are_asked_as_the_site_asks_them() {
        let court = Court::compiled().unwrap();
        let day = NaiveDate::from_ymd_opt(2099, 12, 31).unwrap();
        assert_eq!(court.sale_notices.months(day), ["209912", "210001"]);

        let notices = &court.dividend_notices;
        let list = notices.list_body("B999999", "1002");
        let asked = &list["dma_srchLstprdPbanc"];
        assert_eq!(asked["jdbnDeptCortOfcCd"], "B999999");
        assert_eq!(
            (&asked["jdbnCd"], &asked["dvsFlag"]),
            (&json!("1002"), &json!("C"))
        );
        let row = json!({"cortOfcCd": "B999999", "csNo": "20990130000001", "orddcsDvsCd": "021",
                         "dstrtDemnLstprdYmd": "20991126", "rprsCrdtrNm": "합성채권자"});
        assert_eq!(
            body("asked", sent_back(&row, &notices.objects_fields)),
            json!({"asked": {"cortOfcCd": "B999999", "csNo": "20990130000001",
                   "orddcsDvsCd": "021", "dstrtDemnLstprdYmd": "20991126"}})
        );
        assert_eq!(
            notices.case_of(&row).as_deref(),
            Some("B999999|20990130000001")
        );
        let codes = court.common_codes.asked();
        assert!(
            codes.starts_with("PGJ-AUCTN_GDS_USG_CD&BID_DVS_CD&"),
            "{codes}"
        );
        assert!(codes.contains(",LJH-JH-ULTMT_DVS_CD&"), "{codes}");
    }
}
