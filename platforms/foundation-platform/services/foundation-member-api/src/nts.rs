//! The National Tax Service's record of businesses (data.go.kr nts-businessman): whether a certificate's values match it
//! (진위확인), and how a business stands now by its number alone (상태조회).

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use anyhow::Context as _;
use chrono::NaiveDate;
use outbound_http_infrastructure::{record_response, ProviderRate};
use serde_json::{json, Value};
use tokio::time::Instant;

/// What the tax office's record says of a business number, its opening date, its 대표's name, its trade name and its
/// address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registered {
    /// They match, and the business is open (계속사업자).
    Open,
    /// They match, and the business is suspended (휴업자).
    Suspended,
    /// They match, and the business is closed (폐업자).
    Closed,
    /// They match, and the number was closed because the business pays as one under its head office's (단위과세전환폐업): it
    /// goes on there.
    Merged,
    /// The record does not hold that number with that opening date, name, trade name and address.
    NoMatch,
}

/// The tax office answers, but takes no such values: asked again it says the same.
#[derive(Debug)]
pub struct NotTaken(String);

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the tax office takes no such values: {}", self.0)
    }
}

impl std::error::Error for NotTaken {}

/// What a claim asks the tax office: all must match.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    /// The business number, ten digits.
    pub business_no: &'a str,
    /// The opening date.
    pub start_date: NaiveDate,
    /// The 대표's name.
    pub name: &'a str,
    /// The trade name, or empty: not compared.
    pub trade_name: &'a str,
    /// The address, or empty: not compared.
    pub address: &'a str,
    /// The 주업태, or empty: not compared.
    pub sector: &'a str,
    /// The 주종목, or empty: not compared.
    pub item: &'a str,
    /// The 법인등록번호, or empty: not compared.
    pub corp_no: &'a str,
}

/// The tax office's record of businesses.
#[async_trait::async_trait]
pub trait BusinessRegistry: Send + Sync {
    /// Whether the record holds the business `asked` names, every value matching, and its standing.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered>;

    /// [`Self::validate`] of each of `rows`, in their order, by one call where the record takes many, waited for at most
    /// `within`, or as long as the record may take.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn validate_each(
        &self,
        rows: &[Asked<'_>],
        _within: Option<Duration>,
    ) -> anyhow::Result<Vec<Registered>> {
        let mut found = Vec::with_capacity(rows.len());
        for asked in rows {
            found.push(self.validate(asked).await?);
        }
        Ok(found)
    }
}

/// The National Tax Service's 진위확인 (`api.odcloud.kr nts-businessman/v1/validate`). What a member waits for is asked at
/// once; a run nobody waits on keeps to the pace the tax office answers at.
pub struct NtsRegistry {
    client: reqwest::Client,
    url: String,
    service_key: String,
    rate: ProviderRate,
}

/// The validate operation of the tax office's API.
pub const NTS_VALIDATE_URL: &str = "https://api.odcloud.kr/api/nts-businessman/v1/validate";

/// The longest a member's claim waits for the tax office: past it the claim is kept to ask again, never refused.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(5);

impl NtsRegistry {
    /// The registry at `url` with the data.go.kr service key.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(url: &str, service_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            client: service_shell::outward(crate::SERVICE, "api.odcloud.kr")?.build()?,
            url: url.to_owned(),
            service_key,
            rate: ProviderRate::new("nts-businessman"),
        })
    }
}

impl NtsRegistry {
    /// Posts `body` to the operation at `url` and reads its JSON answer, waited for at most `within` where someone waits on it.
    async fn ask(
        &self,
        url: &str,
        body: &Value,
        within: Option<Duration>,
    ) -> anyhow::Result<Value> {
        let mut asked = self
            .client
            .post(url)
            .query(&[("serviceKey", self.service_key.as_str())])
            .json(body);
        if let Some(within) = within {
            asked = asked.timeout(within);
        }
        let sent = asked.send().await;
        record_response(&self.rate, &sent);
        // Never the error's text: its URL carries the service key.
        let response = sent.map_err(|error| {
            anyhow::anyhow!(
                "the tax office could not be reached (timeout: {})",
                error.is_timeout()
            )
        })?;
        let status = response.status();
        // Any other refusal is of the service, not of what it was asked: it says 401 of a good key as it fails.
        if matches!(status.as_u16(), 400 | 413 | 422) {
            return Err(NotTaken(status.to_string()).into());
        }
        anyhow::ensure!(status.is_success(), "the tax office answered {status}");
        response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("the tax office answered no JSON"))
    }
}

#[async_trait::async_trait]
impl BusinessRegistry for NtsRegistry {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        let body = json!({ "businesses": [row(asked)] });
        registered(&self.ask(&self.url, &body, Some(ANSWER_WITHIN)).await?)
    }

    async fn validate_each(
        &self,
        rows: &[Asked<'_>],
        within: Option<Duration>,
    ) -> anyhow::Result<Vec<Registered>> {
        let sent: Vec<Value> = rows.iter().map(row).collect();
        let body = json!({ "businesses": sent });
        registered_each(&self.ask(&self.url, &body, within).await?, &sent)
    }
}

/// The values of one row that the tax office echoes under `request_param`.
const ROW: [&str; 8] = [
    "b_no", "start_dt", "p_nm", "b_nm", "b_adr", "b_sector", "b_type", "corp_no",
];

/// One row of the validate operation, an empty optional value not compared (v1.1.0's notes).
///
/// `p_nm2` stays out: it is a foreign 대표's Korean name, never a second 대표's.
fn row(asked: &Asked<'_>) -> Value {
    json!({
        "b_no": asked.business_no,
        "start_dt": asked.start_date.format("%Y%m%d").to_string(),
        "p_nm": asked.name,
        "b_nm": asked.trade_name,
        "b_adr": asked.address,
        "b_sector": asked.sector,
        "b_type": asked.item,
        "corp_no": asked.corp_no,
    })
}

/// The standing an answer gives each row of `sent`, told apart by the row it echoes: the spec promises no order.
fn registered_each(answer: &Value, sent: &[Value]) -> anyhow::Result<Vec<Registered>> {
    if let Some(code @ ("BAD_JSON_REQUEST" | "REQUEST_DATA_MALFORMED" | "TOO_LARGE_REQUEST")) =
        answer["status_code"].as_str()
    {
        return Err(NotTaken(code.to_owned()).into());
    }
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    let answered = answer["data"].as_array().map_or(&[][..], Vec::as_slice);
    let said = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().trim().to_owned();
    sent.iter()
        .map(|row| {
            let business = answered
                .iter()
                .find(|business| {
                    ROW.iter()
                        .all(|key| said(&business["request_param"], key) == said(row, key))
                })
                .context("the tax office answered nothing of a row asked")?;
            standing_of(business)
        })
        .collect()
}

/// The tax office's standing of a business by its number alone (상태조회), for one whose opening date nobody holds:
/// it says nothing of who represents it.
#[async_trait::async_trait]
pub trait BusinessStatus: Send + Sync {
    /// The standing of `business_no`: `NoMatch` when the tax office holds no such number.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered>;

    /// The standing of each of `numbers`, at most [`STATUS_BATCH`] of them, by number; a number the answer leaves out
    /// is not in the map.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn statuses(&self, numbers: &[String]) -> anyhow::Result<BTreeMap<String, Registered>> {
        let mut found = BTreeMap::new();
        for number in numbers {
            found.insert(number.clone(), self.status(number).await?);
        }
        Ok(found)
    }

    /// [`Self::statuses`] for a member who waits on it (their listing): asked within [`LISTING_WAITS_WITHIN`], else an
    /// error the caller answers from the standing last kept.
    ///
    /// # Errors
    /// The record could not be asked in time, or answered what it does not document.
    async fn statuses_now(
        &self,
        numbers: &[String],
    ) -> anyhow::Result<BTreeMap<String, Registered>> {
        self.statuses(numbers).await
    }
}

/// The longest a member's listing waits for the tax office's standing of its business: past it the listing goes on the
/// standing last kept.
const LISTING_WAITS_WITHIN: Duration = Duration::from_millis(1500);

/// The most numbers one status call takes (data.go.kr's 상태조회: 100).
pub const STATUS_BATCH: usize = 100;

/// The status operation of the tax office's API.
pub const NTS_STATUS_URL: &str = "https://api.odcloud.kr/api/nts-businessman/v1/status";

/// The longest a run that no person waits on waits for the tax office to let it ask again.
const RUN_WAITS_WITHIN: Duration = Duration::from_secs(60);

#[async_trait::async_trait]
impl BusinessStatus for NtsRegistry {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        let mut found = self.statuses(&[business_no.to_owned()]).await?;
        found
            .remove(business_no)
            .context("the tax office answered nothing of the number")
    }

    async fn statuses(&self, numbers: &[String]) -> anyhow::Result<BTreeMap<String, Registered>> {
        anyhow::ensure!(
            numbers.len() <= STATUS_BATCH,
            "more numbers than one call takes"
        );
        // No fixed spacing: the provider's slow-down signals set the pace.
        if !self
            .rate
            .acquire_by(Instant::now() + RUN_WAITS_WITHIN)
            .await
        {
            anyhow::bail!("the tax office asked to slow down");
        }
        let body = json!({ "b_no": numbers });
        standings(&self.ask(NTS_STATUS_URL, &body, Some(ANSWER_WITHIN)).await?)
    }

    async fn statuses_now(
        &self,
        numbers: &[String],
    ) -> anyhow::Result<BTreeMap<String, Registered>> {
        anyhow::ensure!(
            numbers.len() <= STATUS_BATCH,
            "more numbers than one call takes"
        );
        let body = json!({ "b_no": numbers });
        standings(
            &self
                .ask(NTS_STATUS_URL, &body, Some(LISTING_WAITS_WITHIN))
                .await?,
        )
    }
}

/// The standing of each number an answer of the status operation gives, or why it is not one it documents.
fn standings(answer: &Value) -> anyhow::Result<BTreeMap<String, Registered>> {
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    let mut found = BTreeMap::new();
    for business in answer["data"].as_array().into_iter().flatten() {
        let number = business["b_no"]
            .as_str()
            .context("the tax office answered a standing without its number")?;
        found.insert(number.to_owned(), standing_said(business)?);
    }
    Ok(found)
}

/// The standing the fields both operations answer say.
fn standing_said(status: &Value) -> anyhow::Result<Registered> {
    match status["b_stt_cd"].as_str() {
        Some("01") => Ok(Registered::Open),
        Some("02") => Ok(Registered::Suspended),
        // utcc_yn (단위과세전환폐업여부): anything but its Y is a closing as any other.
        Some("03") if status["utcc_yn"] == "Y" => Ok(Registered::Merged),
        Some("03") => Ok(Registered::Closed),
        // An unregistered number answers an empty code.
        Some("") => Ok(Registered::NoMatch),
        other => anyhow::bail!("the tax office answered b_stt_cd {other:?}"),
    }
}

/// The standing an answer of the validate operation gives, or why it is not one it documents.
fn registered(answer: &Value) -> anyhow::Result<Registered> {
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    standing_of(&answer["data"][0])
}

/// The standing one business of the validate operation's answer has, or why it is not one it documents.
fn standing_of(business: &Value) -> anyhow::Result<Registered> {
    match business["valid"].as_str() {
        Some("02") => Ok(Registered::NoMatch),
        Some("01") => match standing_said(&business["status"])? {
            Registered::NoMatch => {
                anyhow::bail!("the tax office matched a number it has no standing of")
            }
            standing => Ok(standing),
        },
        other => anyhow::bail!("the tax office answered valid {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_as_the_tax_office_documents_it() {
        let open = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "01" } }] });
        assert_eq!(registered(&open).ok(), Some(Registered::Open));
        let closed = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "03" } }] });
        assert_eq!(registered(&closed).ok(), Some(Registered::Closed));
        let suspended = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "02" } }] });
        assert_eq!(registered(&suspended).ok(), Some(Registered::Suspended));
        let no_match = json!({ "status_code": "OK", "data": [{ "valid": "02", "valid_msg": "확인할 수 없습니다." }] });
        assert_eq!(registered(&no_match).ok(), Some(Registered::NoMatch));
        // What it does not document is no refusal: the claim is unavailable and not counted.
        assert!(registered(&json!({ "status_code": "BAD_JSON_REQUEST" })).is_err());
        assert!(registered(&json!({ "status_code": "OK", "data": [] })).is_err());
        let status = |code: &str| json!({ "status_code": "OK", "data": [{ "b_no": "9999900001", "b_stt_cd": code }] });
        let standing = |answer: &Value| {
            standings(answer)
                .ok()
                .and_then(|mut found| found.remove("9999900001"))
        };
        assert_eq!(standing(&status("01")), Some(Registered::Open));
        assert_eq!(standing(&status("02")), Some(Registered::Suspended));
        assert_eq!(standing(&status("03")), Some(Registered::Closed));
        assert_eq!(standing(&status("")), Some(Registered::NoMatch));
        assert!(standings(&status("09")).is_err());
        assert!(
            standings(&json!({ "status_code": "OK", "data": [{ "b_stt_cd": "01" }] })).is_err()
        );
        // A batch answers each number by its own; one left out is not in the map.
        let batch = json!({ "status_code": "OK", "data": [
            { "b_no": "9999900001", "b_stt_cd": "03" }, { "b_no": "9999900002", "b_stt_cd": "02" } ] });
        let found = standings(&batch).ok();
        assert_eq!(found.as_ref().map(BTreeMap::len), Some(2));
        assert_eq!(
            found.and_then(|mut found| found.remove("9999900002")),
            Some(Registered::Suspended)
        );
        assert_eq!(
            standings(&json!({ "status_code": "OK", "data": [] }))
                .ok()
                .map(|found| found.len()),
            Some(0)
        );
        let unknown = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "" } }] });
        assert!(registered(&unknown).is_err());
    }

    /// Every field the tax office answered on 2026-12-21 (one live call each, a public company's number), the numbers
    /// and the name made synthetic: the reading holds for the whole answer, not only the fields it reads.
    #[test]
    fn the_tax_offices_whole_answers_are_read() {
        let open = json!({
            "b_no": "9999900001", "b_stt": "계속사업자", "b_stt_cd": "01", "tax_type": "부가가치세 일반과세자",
            "tax_type_cd": "01", "end_dt": "", "utcc_yn": "N", "tax_type_change_dt": "", "invoice_apply_dt": "",
            "rbf_tax_type": "해당없음", "rbf_tax_type_cd": "99"
        });
        let status = json!({ "request_cnt": 2, "match_cnt": 1, "status_code": "OK", "data": [open, {
            "b_no": "9999900002", "b_stt": "", "b_stt_cd": "", "tax_type": "국세청에 등록되지 않은 사업자등록번호입니다.",
            "tax_type_cd": "", "end_dt": "", "utcc_yn": "", "tax_type_change_dt": "", "invoice_apply_dt": "",
            "rbf_tax_type": "", "rbf_tax_type_cd": ""
        }] });
        let found = standings(&status).ok();
        assert_eq!(
            found,
            Some(BTreeMap::from([
                ("9999900001".to_owned(), Registered::Open),
                ("9999900002".to_owned(), Registered::NoMatch),
            ]))
        );
        // A suspended and a closed business were not asked live: the public specification's fields and codes (1.1.0, read
        // 2026-12-26).
        let documented = |number: &str, name: &str, code: &str, ended: &str| {
            json!({
                "b_no": number, "b_stt": name, "b_stt_cd": code, "tax_type": "부가가치세 일반과세자",
                "tax_type_cd": "01", "end_dt": ended, "utcc_yn": "N", "tax_type_change_dt": "",
                "invoice_apply_dt": "", "rbf_tax_type": "해당없음", "rbf_tax_type_cd": "99"
            })
        };
        let stopped = json!({ "request_cnt": 2, "match_cnt": 2, "status_code": "OK", "data": [
            documented("9999900003", "휴업자", "02", ""), documented("9999900004", "폐업자", "03", "20000101"),
        ] });
        assert_eq!(
            standings(&stopped).ok(),
            Some(BTreeMap::from([
                ("9999900003".to_owned(), Registered::Suspended),
                ("9999900004".to_owned(), Registered::Closed),
            ]))
        );
        // A number closed into its head office's says Y; a value it does not document, or none, closes as before.
        for (code, utcc_yn, standing) in [
            ("03", json!("Y"), Registered::Merged),
            ("03", json!("N"), Registered::Closed),
            ("03", json!(""), Registered::Closed),
            ("03", json!("?"), Registered::Closed),
            ("03", Value::Null, Registered::Closed),
            ("01", json!("Y"), Registered::Open),
            ("02", json!("Y"), Registered::Suspended),
        ] {
            let mut said = documented("9999900005", "", code, "20000101");
            said["utcc_yn"] = utcc_yn;
            let matched =
                json!({ "status_code": "OK", "data": [{ "valid": "01", "status": said }] });
            assert_eq!(registered(&matched).ok(), Some(standing), "{said}");
            let status = json!({ "status_code": "OK", "data": [said] });
            let found = standings(&status).ok();
            assert_eq!(
                found,
                Some(BTreeMap::from([("9999900005".to_owned(), standing)])),
                "{said}"
            );
        }
        let asked = json!({
            "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표", "p_nm2": "", "b_nm": "", "corp_no": "",
            "b_type": "", "b_sector": "", "b_adr": ""
        });
        let no_match = json!({ "request_cnt": 1, "status_code": "OK", "data": [{
            "b_no": "9999900001", "valid": "02", "valid_msg": "확인할 수 없습니다.", "request_param": asked
        }] });
        assert_eq!(registered(&no_match).ok(), Some(Registered::NoMatch));
        // A match carries the status answer's own fields under `status` (not seen live: no public match was asked).
        let matched = json!({ "request_cnt": 1, "valid_cnt": 1, "status_code": "OK", "data": [{
            "b_no": "9999900001", "valid": "01", "request_param": asked, "status": open
        }] });
        assert_eq!(registered(&matched).ok(), Some(Registered::Open));
    }

    /// The rows are told apart by what the tax office echoes, in whatever order it answers them.
    #[test]
    fn each_row_is_answered_by_the_one_it_echoes() {
        let sent = |trade_name: &str, address: &str| {
            json!({
                "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표", "b_nm": trade_name,
                "b_adr": address, "b_sector": "", "b_type": "", "corp_no": ""
            })
        };
        let (named, placed) = (sent("합성 상회", ""), sent("", "예시로 99"));
        let answer = json!({ "status_code": "OK", "data": [
            { "valid": "02", "request_param": { "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표",
              "b_adr": "예시로 99" } },
            { "valid": "01", "request_param": named, "status": { "b_stt_cd": "01" } },
        ] });
        assert_eq!(
            registered_each(&answer, &[named, placed]).ok(),
            Some(vec![Registered::Open, Registered::NoMatch])
        );
        // A row it says nothing of is no refusal: the claim is unavailable.
        assert!(registered_each(&answer, &[sent("합성상회", "")]).is_err());
        // Nor is it one of the values, as an answer that takes none of them is.
        let of_the_service = |answer: &Value| {
            registered_each(answer, &[sent("합성상회", "")])
                .is_err_and(|error| !error.is::<NotTaken>())
        };
        assert!(
            of_the_service(&answer) && of_the_service(&json!({ "status_code": "INTERNAL_ERROR" }))
        );
        assert!(!of_the_service(
            &json!({ "status_code": "BAD_JSON_REQUEST" })
        ));
    }
}
