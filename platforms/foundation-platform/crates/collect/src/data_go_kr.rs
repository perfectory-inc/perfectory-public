//! The data.go.kr gateway, which every open API of the portal is asked through: how it answers, how it limits, and one
//! API asked to the last page.

use std::{
    sync::atomic::{AtomicU16, Ordering},
    time::Duration,
};

use anyhow::{bail, ensure, Context as _};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use collection_domain::CollectionError;
use foundation_publisher_core::provider_outcome::Stopped;
use outbound_http_infrastructure::{
    classify_response, execute_paced, quota_fields, slow_down_of_transport, AttemptError, Backoff,
    OutboundHttpError, ProviderRate, ResilienceAudit, ResilienceCtx, RetryDecision, SlowDown,
    DATA_GO_KR,
};
use reqwest::RequestBuilder;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::{http::Http, source::Whole};

/// Korea's time ahead of UTC, all year.
pub const KST_HOURS: i64 = 9;

#[derive(Clone, Debug, Deserialize)]
pub struct ResultCodes {
    pub ok: String,
    pub no_data: String,
}

/// The KST calendar date of an instant (Korea has no daylight saving time).
pub fn kst_date(at: DateTime<Utc>) -> NaiveDate {
    (at + chrono::Duration::hours(KST_HOURS)).date_naive()
}

/// When a parked data.go.kr API may be asked again: the gateway's daily quotas reset at the next KST
/// midnight.
pub fn quota_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    (kst_date(now) + chrono::Duration::days(1))
        .and_time(NaiveTime::MIN)
        .and_utc()
        - chrono::Duration::hours(KST_HOURS)
}

/// How one response reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer {
    /// `00`: the page's items and the total the provider reports.
    Rows { items: Vec<JsonValue>, total: u64 },
    /// `03`: nothing for this request.
    NoData,
    /// The gateway's daily quota for this API is spent (HTTP 429 or code 22).
    QuotaRefused,
}

/// The data.go.kr gateway's own answers about the call volume, from its published error table
/// (`OpenAPI` 에러코드 안내, <https://www.data.go.kr/data/15157207/openapi.do>): 22 the API's daily
/// quota is spent, 23 too many calls in a short time (per second), 05 the gateway timed out.
const GATEWAY_QUOTA_CODE: &str = "22";
const GATEWAY_QUOTA_NAME: &str = "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR";
const GATEWAY_PER_SECOND_CODE: &str = "23";
const GATEWAY_PER_SECOND_NAME: &str = "LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR";
const GATEWAY_TIMEOUT_CODE: &str = "05";
/// Its answers to one it does not serve, from the same table: 20 no access to the API, 21 the key is stopped, 29 an address
/// it blocks, 30 a key not registered, 31 expired, 32 an address not registered, 33 an unsigned call.
const GATEWAY_REFUSALS: [&str; 7] = ["20", "21", "29", "30", "31", "32", "33"];

/// The gateway's code for an answer, read from its envelope only, never from the data: the
/// `resultCode` of a JSON answer (`header`, `result` or a `response` wrapper), or for the gateway's
/// XML error envelope its `returnReasonCode`, else the code its `returnAuthMsg` names.
fn result_code(body: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<JsonValue>(body) {
        let value = value.get("response").unwrap_or(&value);
        return ["header", "result"]
            .iter()
            .find_map(|part| value[*part]["resultCode"].as_str())
            // The gateway's own refusal in JSON (`_type=json`), as answered 2026-12-04 with HTTP 429.
            .or_else(|| {
                value["OpenAPI_ServiceResponse"]["cmmMsgHeader"]["returnReasonCode"].as_str()
            })
            .map(str::to_owned);
    }
    let xml_field = |name: &str| {
        let open = format!("<{name}>");
        let start = body.find(&open)? + open.len();
        let end = start + body[start..].find('<')?;
        Some(body[start..end].trim().to_owned())
    };
    xml_field("returnReasonCode").or_else(|| match xml_field("returnAuthMsg")?.as_str() {
        GATEWAY_QUOTA_NAME => Some(GATEWAY_QUOTA_CODE.to_owned()),
        GATEWAY_PER_SECOND_NAME => Some(GATEWAY_PER_SECOND_CODE.to_owned()),
        _ => None,
    })
}

/// Whether an answer is the gateway's daily quota answer: code 22, or HTTP 429 that the
/// rate-limit fields do not call a short-time limit.
/// The day's quota answer, in the provider's own words: code 22, or HTTP 429 saying its quota is
/// exceeded. The rate-limit fields never decide it: data.go.kr sends `X-RateLimit-*` without a window,
/// and some of its APIs count a window of seconds there (`limit 35`; 2026-12-02 RTMS run 7dc66e5d
/// stopped seven APIs for the day on `remaining 0` after answering 59 to 4,143 calls each).
fn is_quota_answer(status: u16, body: &str) -> bool {
    result_code(body).as_deref() == Some(GATEWAY_QUOTA_CODE)
        || (status == 429 && body.to_ascii_lowercase().contains("quota exceeded"))
}

/// Whether an answer asks us to slow down rather than being read: code 23 or 05,
/// HTTP 503 or 504, or any HTTP 429 that is not the day's quota answer (a window of the rate-limit
/// fields spent says slow down, never stop for the day). The daily quota answer is not one: it stops
/// the API until the next KST day ([`Answer::QuotaRefused`]).
pub fn gateway_throttle(status: u16, body: &str) -> Option<SlowDown> {
    let code = result_code(body);
    if code.as_deref() == Some(GATEWAY_PER_SECOND_CODE) {
        return Some(SlowDown::ProviderCode(GATEWAY_PER_SECOND_CODE.to_owned()));
    }
    if code.as_deref() == Some(GATEWAY_TIMEOUT_CODE) {
        return Some(SlowDown::ProviderCode(GATEWAY_TIMEOUT_CODE.to_owned()));
    }
    if is_quota_answer(status, body) {
        return None;
    }
    SlowDown::of_status_code(status)
}

/// Reads a response, refusing anything that is neither rows, an empty answer nor the quota answer.
///
/// The data.go.kr 표준데이터 `OpenAPI` (the file-data collector) answers the same header and
/// body under a `response` wrapper, with `body.items` the array itself.
pub fn read_answer(codes: &ResultCodes, status: u16, body: &str) -> anyhow::Result<Answer> {
    if is_quota_answer(status, body) {
        return Ok(Answer::QuotaRefused);
    }
    let refusal = result_code(body).filter(|code| GATEWAY_REFUSALS.contains(&code.as_str()));
    if refusal.is_some() || matches!(status, 401 | 403 | 407) {
        return Err(CollectionError::ProviderAcquisitionBlocked(format!(
            "the provider refuses the key: HTTP {status}, code {}",
            refusal.as_deref().unwrap_or("none")
        ))
        .into());
    }
    if !(200..300).contains(&status) {
        // The gateway's refusal names itself (SERVICE_KEY_IS_NOT_REGISTERED_ERROR, say); it never
        // carries the key.
        let refusal = serde_json::from_str::<JsonValue>(body)
            .ok()
            .and_then(|value| {
                value["OpenAPI_ServiceResponse"]["cmmMsgHeader"]["errMsg"]
                    .as_str()
                    .map(str::to_owned)
            });
        bail!(
            "the provider answered HTTP {status}{}",
            refusal.map(|text| format!(" {text}")).unwrap_or_default()
        );
    }
    let value: JsonValue = serde_json::from_str(body).map_err(|_| {
        // An XML body here is the gateway's own error (an unregistered key, say); its text is the
        // only description, and it never carries the key.
        anyhow::anyhow!(
            "the provider answered a body that is not JSON: {}",
            body.chars().take(200).collect::<String>()
        )
    })?;
    let value = value.get("response").cloned().unwrap_or(value);
    let header = if value["header"].is_object() {
        &value["header"]
    } else {
        &value["result"]
    };
    let code = header["resultCode"].as_str().unwrap_or_default();
    if code == codes.no_data {
        return Ok(Answer::NoData);
    }
    if code != codes.ok {
        bail!(
            "the provider refused the request: resultCode {code:?} {:?}",
            header["resultMsg"].as_str().unwrap_or_default()
        );
    }
    let body = &value["body"];
    let total = match &body["totalCount"] {
        JsonValue::Number(number) => number.as_u64(),
        JsonValue::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .context("a 00 answer carries no totalCount")?;
    // One item comes back as an object, several as an array, none as an empty string.
    let items = match (&body["items"], &body["items"]["item"]) {
        (JsonValue::Array(items), _) | (_, JsonValue::Array(items)) => items.clone(),
        (_, JsonValue::Object(_)) => vec![body["items"]["item"].clone()],
        _ => Vec::new(),
    };
    Ok(Answer::Rows { items, total })
}

/// How a data.go.kr HTTP 429 that is not the quota's answer is waited out (addenda 2026-12-03 b and
/// 2026-12-04 e): it is the API's per-second limit (the portal's code 23, `X-RateLimit-Limit 35`), whose block of
/// about a minute the pace layer's attempts (250 ms, full jitter) never outlast, and which another user of the key
/// shares (2026-12-04: the old gongzzang production's daily batch, 17:00-17:50Z). The standard exponential backoff
/// with full jitter, from 1 s doubling to 32 s, as long as the 429 lasts; the API's rate is cut once per block and
/// held for any `Retry-After` (`ProviderRate::throttled`). Tests wait milliseconds.
const WINDOW: Backoff = Backoff {
    initial: if cfg!(any(test, feature = "test-fixtures")) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(1)
    },
    max: if cfg!(any(test, feature = "test-fixtures")) {
        Duration::from_millis(32)
    } else {
        Duration::from_secs(32)
    },
    jitter: true,
};

/// A transport failure as one attempt's outcome: a timeout or a lost connection slows the API
/// down; anything else ends the request. The URL holds the key, so it is never printed.
fn transport_failure(label: &str, error: reqwest::Error) -> AttemptError {
    let slow_down = slow_down_of_transport(&error);
    let message = format!("{label} request failed: {}", error.without_url());
    match slow_down {
        Some(slow_down) => AttemptError::Throttled {
            message,
            slow_down,
            retry_after: None,
        },
        None => AttemptError::Fatal(OutboundHttpError::new(message)),
    }
}

/// What one data.go.kr call came to.
pub struct GatewayCall {
    /// Requests sent, every retry counted: what the provider's quota counts.
    pub attempts: u32,
    /// The final answer's HTTP status and body, or why there was none.
    pub answer: anyhow::Result<(u16, String)>,
    /// The API's answers were lost too many times in a row: the run stops asking it
    /// ([`ProviderRate::unreachable`]); a later run asks it again.
    pub unreachable: bool,
}

/// One data.go.kr call at its API's adaptive rate, the one way every data.go.kr collector asks: the attempts wait for the API's send
/// token, the gateway's volume answers ([`gateway_throttle`]), a timeout or a lost connection cut the rate and are asked again until the
/// API is unreachable for the run, and the provider's rate-limit fields are recorded. `request` carries the service key; no error prints it.
pub async fn call_gateway(
    rate: &ProviderRate,
    label: &str,
    request: &RequestBuilder,
) -> GatewayCall {
    let sent_before = rate.requests();
    // The last answer's HTTP status, so a 429 that outlasted the attempts parks the API (below).
    let last_status = AtomicU16::new(0);
    let last = &last_status;
    let audit = ResilienceAudit::new("data.go.kr");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &DATA_GO_KR,
        audit: &audit,
    };
    let attempt = || async move {
        last.store(0, Ordering::Relaxed);
        let request = request
            .try_clone()
            .ok_or_else(|| OutboundHttpError::new(format!("{label} streams its body")))?;
        let response = request
            .send()
            .await
            .map_err(|error| transport_failure(label, error))?;
        let status = response.status();
        let headers = response.headers().clone();
        rate.observe_answer(label, status.as_u16(), quota_fields(&headers));
        let body = response
            .text()
            .await
            .map_err(|error| transport_failure(label, error))?;
        last.store(status.as_u16(), Ordering::Relaxed);
        if let Some(slow_down) = gateway_throttle(status.as_u16(), &body) {
            let retry_after = match classify_response(status, &headers) {
                RetryDecision::Retryable { retry_after } => retry_after,
                RetryDecision::NotRetryable => None,
            };
            return Err(AttemptError::Throttled {
                message: format!("{label} answered HTTP {status} {slow_down:?}"),
                slow_down,
                retry_after,
            });
        }
        Ok((status.as_u16(), body))
    };
    let mut answer = execute_paced(&ctx, rate, &attempt).await;
    // A 429 that is not the quota's answer is the API's per-second limit, shared with whoever else asks with the
    // key: wait it out on the backoff, however long, and ask again. Only
    // the platform's run ceiling bounds it (dagster.yaml run_monitoring).
    for wait in 1_u32.. {
        if answer.is_ok() || rate.unreachable() || last_status.load(Ordering::Relaxed) != 429 {
            break;
        }
        // The rate's own wait on the shared backoff (counted in its evidence as a failure): a collector
        // waits only on its provider's rate (semgrep rule tools/semgrep/rules/collectors-wait-only-on-the-provider.yml).
        rate.wait_after_failure(&WINDOW, wait, tokio::time::Instant::now() + WINDOW.max)
            .await;
        answer = execute_paced(&ctx, rate, &attempt).await;
    }
    let answer = answer.map_err(|error| anyhow::anyhow!("{label} failed: {error}"));
    let unreachable = rate.unreachable();
    GatewayCall {
        attempts: u32::try_from(rate.requests() - sent_before).unwrap_or(u32::MAX),
        answer,
        unreachable,
    }
}

/// How often the pages of one list are asked from the first while its count moves.
const PASSES: usize = 3;

/// One API of the portal, asked with a service key at its own rate.
pub struct OpenApi {
    path: String,
    operation: String,
    codes: ResultCodes,
    /// What every request says, the key first. It is in no line and no error.
    said: Vec<(&'static str, String)>,
    rate: ProviderRate,
}

impl OpenApi {
    /// The API at `path`, whose operation is the path's last name.
    #[must_use]
    pub fn new(
        path: &str,
        codes: ResultCodes,
        key: String,
        said: impl IntoIterator<Item = (&'static str, String)>,
    ) -> Self {
        let operation = path.rsplit('/').next().unwrap_or(path).to_owned();
        Self {
            path: path.to_owned(),
            rate: ProviderRate::new(operation.as_str()),
            operation,
            codes,
            said: [("serviceKey", key)].into_iter().chain(said).collect(),
        }
    }

    /// Asks every page of `params`, `page_rows` rows each, and adds each answer's line to `lines`. When the count moves
    /// meanwhile a row that came or went moved another over a page's edge, so the pages are asked again from the first.
    ///
    /// # Errors
    /// The pages hold other than the count, or the count does not hold still. [`Stopped`] as [`Self::ask`].
    pub async fn pages(
        &self,
        params: &[(&'static str, String)],
        page_rows: u64,
        at: DateTime<Utc>,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<Whole> {
        let before = lines.len();
        for _ in 0..PASSES {
            lines.truncate(before);
            if let Some(whole) = self.pass(params, page_rows, at, http, lines).await? {
                return Ok(whole);
            }
        }
        bail!(
            "{} {params:?}: the provider's count moved in each of {PASSES} passes",
            self.operation
        )
    }

    /// One pass of [`Self::pages`]; none when the count moved.
    async fn pass(
        &self,
        params: &[(&'static str, String)],
        page_rows: u64,
        at: DateTime<Utc>,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<Option<Whole>> {
        let (mut received, mut counted) = (0, None);
        for page in 1_u64.. {
            let mut paged = params.to_vec();
            paged.push(("pageNo", page.to_string()));
            paged.push(("numOfRows", page_rows.to_string()));
            let (answer, line) = self.ask(&paged, at, http).await?;
            lines.push(line);
            let (rows, total) = match answer {
                Answer::Rows { items, total } => (u64::try_from(items.len())?, total),
                Answer::NoData | Answer::QuotaRefused => (0, counted.unwrap_or(0)),
            };
            if *counted.get_or_insert(total) != total {
                return Ok(None);
            }
            received += rows;
            if rows == 0 || received >= total {
                return Whole::counted(received, total)
                    .with_context(|| format!("{} {params:?}", self.operation))
                    .map(Some);
            }
        }
        bail!("{} {params:?}: there is a last page", self.operation)
    }

    /// Asks once, and returns the answer with its line: the request without the key, and the body as received.
    ///
    /// # Errors
    /// The provider refuses. [`Stopped`] when the day's quota is spent, or the API's answers were lost too many times in a
    /// row.
    pub async fn ask(
        &self,
        params: &[(&'static str, String)],
        at: DateTime<Utc>,
        http: &Http,
    ) -> anyhow::Result<(Answer, String)> {
        let stopped = || {
            Stopped(format!(
                "{}: its answers were lost too many times in a row",
                self.operation
            ))
        };
        ensure!(!self.rate.unreachable(), stopped());
        let request = http.get(&self.path).query(&self.said).query(params);
        let call = call_gateway(&self.rate, &self.operation, &request).await;
        ensure!(!call.unreachable, stopped());
        let (status, body) = call.answer?;
        let answer = read_answer(&self.codes, status, &body)
            .with_context(|| format!("{} {params:?}", self.operation))?;
        ensure!(
            answer != Answer::QuotaRefused,
            Stopped(format!(
                "{}: the day's quota is spent until {}",
                self.operation,
                quota_reset(at).to_rfc3339()
            ))
        );
        let request: serde_json::Map<String, JsonValue> = params
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.as_str().into()))
            .collect();
        let line = serde_json::to_string(&json!({
            "operation": self.operation,
            "request": request,
            "requested_at_utc": at.to_rfc3339(),
            "http_status": status,
            "body": body,
        }))?;
        Ok((answer, line))
    }
}

#[cfg(test)]
mod tests;
