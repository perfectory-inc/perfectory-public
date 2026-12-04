//! 차세대 온비드 public sale from data.go.kr, Bronze collection (root ADR-0280).
//!
//! One run, every hour: the announcement list and the announcement bid-result list for their
//! opening windows; the full open-item list when the contract's interval has passed since the last
//! complete pass; and the bid result of each item condition that left the list, oldest first. Each
//! API's responses of one run land as one gzip JSON Lines Bronze object, one line per request:
//! the request's parameters (never the service key), its HTTP status and the response body as
//! received. Nothing here interprets a row beyond what the run itself needs (paging, the item keys
//! that decide which results to ask): the Silver load parses the lines
//! (`load-data-go-kr-onbid-silver`, root ADR-0559).
//!
//! data.go.kr counts each API's calls separately per KST day (the gateway's X-RateLimit-Limit). Each
//! API asks at its own adaptive rate (root ADR-0629: no fixed spacing; a throttling answer, a timeout
//! or a lost connection cuts the rate, a `Retry-After` holds the API) and uses the provider's whole
//! quota: the gateway's quota answer (HTTP 429 or code 22), or an answer whose X-RateLimit-Remaining
//! is 0, stops that API until the next KST day; the run does not fail. Any other answer that is
//! neither rows (`00`) nor an empty answer (`03`) fails the run: a key or parameter problem, or the
//! gateway's blocked-address answer (code 29), must never read as "no items". Calls are counted in
//! the state file even when a run fails.
//!
//! The endpoints, parameters, limits and intervals come from `data-go-kr-onbid.contract.json`, the
//! same file the Silver load reads.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU16, Ordering},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::ledger_pool;
use outbound_http_infrastructure::{
    classify_response, execute_paced, quota_fields, slow_down_of_transport, AttemptError,
    LearnedRate, OutboundHttpError, ProviderRate, RateEvidence, ResilienceAudit, ResilienceCtx,
    RetryDecision, SlowDown, DATA_GO_KR,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};

use crate::bronze_object_storage::{
    live_write_bronze_object_storage_from_env, live_write_bronze_streaming_object_storage_from_env,
    live_write_target_preflight,
};
use crate::public_data_control_support::{optional_env_value, required_env_value, write_json_file};

/// `infra/lakehouse/contracts/data-go-kr-onbid.contract.json`, as compiled in.
pub(crate) const CONTRACT_JSON: &str =
    include_str!("../../../infra/lakehouse/contracts/data-go-kr-onbid.contract.json");
const PROVIDER: &str = "data.go.kr";
const PREFIX: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_ONBID";
const SERVICE_KEY_ENV: &str = "DATA_GO_KR_SERVICE_KEY";
const MANIFEST_SCHEMA: &str = "foundation-platform.data_go_kr_onbid_collect.v1";
const STATE_SCHEMA: &str = "foundation-platform.data_go_kr_onbid_state.v1";
const KST_HOURS: i64 = 9;

/// The four APIs, by the contract's names for them.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Api {
    AnnouncementList,
    AnnouncementBidResultList,
    ItemList,
    ItemBidResult,
    /// 물건상세 (getRlstDtlInf2): the open item conditions' full detail, incl. photo/attachment URLs.
    ItemDetail,
    /// 물건상세 입찰정보 (getCltrBidInf2, root ADR-0340 §3): once per open item.
    ItemBidInfo,
    /// 공고상세 (getPbancDtlInf2, root ADR-0340 §3): once per listed announcement.
    AnnouncementDetail,
}

impl Api {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::AnnouncementList => "announcement_list",
            Self::AnnouncementBidResultList => "announcement_bid_result_list",
            Self::ItemList => "item_list",
            Self::ItemBidResult => "item_bid_result",
            Self::ItemDetail => "item_detail",
            Self::ItemBidInfo => "item_bid_info",
            Self::AnnouncementDetail => "announcement_detail",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Endpoint {
    pub(crate) dataset_slug: String,
    pub(crate) operation: String,
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) page_size: Option<u32>,
    #[serde(default)]
    pub(crate) item_type_code: Option<String>,
    #[serde(default)]
    pub(crate) opening_window_days_before: Option<i64>,
    #[serde(default)]
    pub(crate) opening_window_days_after: Option<i64>,
    #[serde(default)]
    pub(crate) private_contract_flags: Vec<String>,
    /// At most this many of this endpoint's item-keyed calls per run, so one run stays within the
    /// job's time limit (item_detail backfills many open items; without this the run times out).
    #[serde(default)]
    pub(crate) per_run_limit: Option<u32>,
    #[serde(default)]
    pub(crate) retry_after_hours: Option<i64>,
    #[serde(default)]
    pub(crate) max_asks: Option<u32>,
    /// item_detail: the list-row fields whose digest says the condition changed and its detail is
    /// owed again (root ADR-0330 §2).
    #[serde(default)]
    pub(crate) refresh_on_list_fields: Vec<String>,
    /// item_detail: the list-row field holding the round's bid end (KST `yyyyMMddHHmm[ss]`), the
    /// order details are owed in (root ADR-0330 §2).
    #[serde(default)]
    pub(crate) bid_end_field: Option<String>,
    pub(crate) every_hours: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ResultCodes {
    pub(crate) ok: String,
    pub(crate) no_data: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SourceContract {
    pub(crate) base_url: String,
    pub(crate) user_agent: String,
    pub(crate) request_timeout_seconds: u64,
    pub(crate) result_type: String,
    pub(crate) result_codes: ResultCodes,
    pub(crate) property_division_codes: BTreeMap<String, JsonValue>,
    pub(crate) item_list: Endpoint,
    pub(crate) announcement_list: Endpoint,
    pub(crate) announcement_bid_result_list: Endpoint,
    pub(crate) item_bid_result: Endpoint,
    pub(crate) item_detail: Endpoint,
    pub(crate) item_bid_info: Endpoint,
    pub(crate) announcement_detail: Endpoint,
    pub(crate) media: Media,
}

impl SourceContract {
    pub(crate) const fn endpoint(&self, api: Api) -> &Endpoint {
        match api {
            Api::AnnouncementList => &self.announcement_list,
            Api::AnnouncementBidResultList => &self.announcement_bid_result_list,
            Api::ItemList => &self.item_list,
            Api::ItemBidResult => &self.item_bid_result,
            Api::ItemDetail => &self.item_detail,
            Api::ItemBidInfo => &self.item_bid_info,
            Api::AnnouncementDetail => &self.announcement_detail,
        }
    }

    fn property_codes(&self) -> Vec<String> {
        self.property_division_codes
            .keys()
            .filter(|key| !key.starts_with('$'))
            .cloned()
            .collect()
    }
}

pub(crate) fn source_contract() -> anyhow::Result<SourceContract> {
    serde_json::from_str(CONTRACT_JSON).context("data-go-kr-onbid.contract.json is not valid")
}

/// One item condition, the key of the item list and of a bid result.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub(crate) struct ItemKey {
    pub(crate) cltr_mng_no: String,
    pub(crate) pbct_cdtn_no: i64,
}

/// A closed item condition whose result is still owed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct PendingResult {
    pub(crate) key: ItemKey,
    pub(crate) closed_at_utc: DateTime<Utc>,
    pub(crate) asks: u32,
    pub(crate) next_ask_at_utc: DateTime<Utc>,
}

/// Calls spent per API on one KST day.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Budget {
    pub(crate) kst_date: Option<NaiveDate>,
    pub(crate) calls: BTreeMap<String, u32>,
    /// APIs parked for this KST day: the gateway's quota answer (code 22 or a 429 saying the quota is spent).
    /// Any other HTTP 429 is waited out ([`call_gateway`], root ADR-0629, addendum 2026-12-04 e). The field was
    /// `quota_refused`, which also held such 429s under the day's rule (2026-12-03); a state that still has it
    /// loads without them.
    #[serde(default)]
    pub(crate) quota_answered: BTreeSet<String>,
    /// 물건상세 media downloads attempted on this KST day (ADR-0296 §2), bounded by the contract's
    /// `media.daily_download_limit`.
    #[serde(default)]
    pub(crate) media_downloads: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    #[serde(default)]
    pub(crate) budget: Budget,
    #[serde(default)]
    pub(crate) pace: Option<LearnedRate>,
    /// The start of the last item pass that read every combination to its last page.
    #[serde(default)]
    pub(crate) last_complete_item_pass_utc: Option<DateTime<Utc>>,
    /// The item conditions that pass held; `None` before the first complete pass.
    #[serde(default)]
    pub(crate) open_items: Option<BTreeSet<ItemKey>>,
    #[serde(default)]
    pub(crate) pending_results: Vec<PendingResult>,
    /// Closed conditions the provider still had no result for after `max_asks`.
    #[serde(default)]
    pub(crate) results_given_up: u64,
    /// What the last complete item pass said about each open condition (root ADR-0330 §2).
    #[serde(default, with = "keyed")]
    pub(crate) listed: BTreeMap<ItemKey, Listed>,
    /// Root ADR-0330's per-round marks, read only to be folded into `items` (root ADR-0339 §1) and
    /// then empty. (The earlier `detailed` set is not read at all.)
    #[serde(default, with = "keyed", skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) details: BTreeMap<ItemKey, DetailMark>,
    /// Open items (`cltrMngNo`) whose 물건상세 was fetched AND whose media all landed (root ADR-0330
    /// §1, per item by root ADR-0339 §1): the media belong to the item, so one detail serves every
    /// round of it. Pruned each run to the still-listed items.
    #[serde(default)]
    pub(crate) items: BTreeMap<String, ItemMark>,
    /// Open items not yet complete whose photos all landed (only appraisals owed), with the list
    /// digests they were fetched at: asked after every item still owed photos (root ADR-0339
    /// footnote 2026-10-29). Pruned like `items`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) photos_landed: BTreeMap<String, ItemMark>,
    /// Items that left the list before their 물건상세 landed → asks so far (root ADR-0542,
    /// `closed.rs`). Not pruned by the list: that is what they left.
    #[serde(default, with = "keyed", skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) closed_owed: BTreeMap<ItemKey, u32>,
    /// Open items whose 물건상세 입찰정보 was received (root ADR-0340 §3): the same unit and the same
    /// "changed" rule as `items`, without media. Pruned each run to the still-listed items.
    #[serde(default)]
    pub(crate) bid_infos: BTreeMap<String, ItemMark>,
    /// Announcements (`pbancMngNo`) whose 공고상세 was received and whose attachments all landed, with
    /// the digest of the announcement-list row they were fetched at (root ADR-0340 §3). Pruned to the
    /// announcements a complete announcement list still holds.
    #[serde(default)]
    pub(crate) announcements: BTreeMap<String, String>,
    /// Media URL → its stored blob, for the open items only: a URL already stored is not
    /// downloaded again (root ADR-0330 §3).
    #[serde(default)]
    pub(crate) media: BTreeMap<String, MediaRef>,
}

/// One open condition as the item list showed it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Listed {
    /// The bid end as 14 KST digits (`yyyyMMddHHmmss`); `None` when the row has none.
    pub(crate) bid_ends_kst: Option<String>,
    /// Digest of the contract's `refresh_on_list_fields` values.
    pub(crate) digest: String,
}

/// A condition whose detail and media were complete (root ADR-0330's per-round mark).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DetailMark {
    /// The list digest it was fetched at; empty when fetched before the item list was read.
    pub(crate) digest: String,
    /// Photos stored for it.
    pub(crate) photos: u32,
}

/// An item whose detail and media are complete (root ADR-0339 §1).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ItemMark {
    /// The list digests its rounds showed when it was fetched; empty when fetched before the item
    /// list was read. A round showing a digest outside this set makes the item owed again.
    pub(crate) seen: BTreeSet<String>,
    /// Photos stored for it.
    pub(crate) photos: u32,
    /// Of those, the photos whose original is stored too (root ADR-0486); 0 in a mark written before.
    #[serde(default)]
    pub(crate) originals: u32,
    /// The media fields its detail was mirrored under (`coverage::MEDIA_FIELDS`); an item completed
    /// under fewer is fetched once more, without re-downloading what is stored (root ADR-0340 §4).
    #[serde(default)]
    pub(crate) media_fields: u32,
}

/// A stored media file, as the detail Bronze line is rewritten to point at it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct MediaRef {
    pub(crate) sha256: String,
    /// The extension (`jpg`, `pdf`, …), `MediaFormat::extension`.
    pub(crate) media_format: String,
    pub(crate) size_bytes: u64,
    /// The item it was seen for, so the memo is pruned with the open items.
    pub(crate) cltr_mng_no: String,
    /// The received file this one is the display master of (root ADR-0503); absent before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source: Option<crate::media_store::SourceMedia>,
}

/// A map keyed by `ItemKey` as a JSON list of `[key, value]` pairs (JSON keys are strings only).
mod keyed {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::ItemKey;

    pub(crate) fn serialize<S: Serializer, V: Serialize>(
        map: &BTreeMap<ItemKey, V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map.iter())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<ItemKey, V>, D::Error> {
        Ok(Vec::<(ItemKey, V)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

/// The state file as read: parsed straight from the file into the state.
#[derive(Deserialize)]
struct StateFile {
    schema_version: String,
    state: State,
}

/// The state file as written: serialized straight from the state into the file.
#[derive(Serialize)]
struct StateFileRef<'s> {
    schema_version: &'static str,
    state: &'s State,
}

impl State {
    /// Reads the state from its file, one copy of it in memory: the file is parsed as it is read,
    /// into the state itself. Reading the whole file, parsing it into a JSON tree, cloning the
    /// `state` subtree and only then building the state held four forms of it at once; the state
    /// grows with the open items (every stored media URL), and a run that asked almost nothing
    /// (2.5 s of CPU) still peaked at 821 MB (measured 2026-11-23).
    fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let file = std::fs::File::open(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let read: StateFile = serde_json::from_reader(std::io::BufReader::new(file))
            .with_context(|| format!("{} does not hold a state", path.display()))?;
        ensure!(
            read.schema_version == STATE_SCHEMA,
            "{} is not a {STATE_SCHEMA} file",
            path.display()
        );
        Ok(read.state)
    }

    /// Writes the state to its file as it is serialized (no JSON tree, no buffer of the whole file),
    /// then installs it by rename.
    fn save(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("json.tmp");
        let mut writer = std::io::BufWriter::new(
            std::fs::File::create(&tmp)
                .with_context(|| format!("failed to write {}", tmp.display()))?,
        );
        serde_json::to_writer_pretty(
            &mut writer,
            &StateFileRef {
                schema_version: STATE_SCHEMA,
                state: self,
            },
        )
        .with_context(|| format!("failed to write {}", tmp.display()))?;
        writer
            .flush()
            .with_context(|| format!("failed to write {}", tmp.display()))?;
        drop(writer);
        std::fs::rename(&tmp, path).with_context(|| format!("failed to install {}", path.display()))
    }

    /// Starts a new KST day's counts when the day changed.
    pub(crate) fn roll_budget(&mut self, now: DateTime<Utc>) {
        let today = kst_date(now);
        if self.budget.kst_date != Some(today) {
            self.budget = Budget {
                kst_date: Some(today),
                ..Budget::default()
            };
        }
    }
}

/// The KST calendar date of an instant (Korea has no daylight saving time).
pub(crate) fn kst_date(at: DateTime<Utc>) -> NaiveDate {
    (at + chrono::Duration::hours(KST_HOURS)).date_naive()
}

/// How one response reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Answer {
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

/// Whether an answer asks us to slow down rather than being read (root ADR-0629): code 23 or 05,
/// HTTP 503 or 504, or any HTTP 429 that is not the day's quota answer (a window of the rate-limit
/// fields spent says slow down, never stop for the day). The daily quota answer is not one: it stops
/// the API until the next KST day ([`Answer::QuotaRefused`]).
pub(crate) fn gateway_throttle(status: u16, body: &str) -> Option<SlowDown> {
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
/// The data.go.kr 표준데이터 `OpenAPI` (the file-data collector, ADR-0401) answers the same header and
/// body under a `response` wrapper, with `body.items` the array itself.
pub(crate) fn read_answer(codes: &ResultCodes, status: u16, body: &str) -> anyhow::Result<Answer> {
    if is_quota_answer(status, body) {
        return Ok(Answer::QuotaRefused);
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

/// The item key of a list row, or why it has none.
pub(crate) fn item_key(item: &JsonValue) -> anyhow::Result<ItemKey> {
    let cltr_mng_no = item["cltrMngNo"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .context("an item has no cltrMngNo")?
        .trim()
        .to_owned();
    let pbct_cdtn_no = match &item["pbctCdtnNo"] {
        JsonValue::Number(number) => number.as_i64(),
        JsonValue::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .context("an item has no pbctCdtnNo")?;
    Ok(ItemKey {
        cltr_mng_no,
        pbct_cdtn_no,
    })
}

/// Item conditions open in the previous complete pass and absent from this one: their bidding
/// ended. Added to the owed results once each (and to the closed items, root ADR-0542).
pub(crate) fn close_vanished(
    state: &mut State,
    current: BTreeSet<ItemKey>,
    pass_started: DateTime<Utc>,
) -> usize {
    let owed = state
        .pending_results
        .iter()
        .map(|pending| pending.key.clone())
        .collect::<BTreeSet<_>>();
    let vanished = state
        .open_items
        .as_ref()
        .map(|previous| {
            previous
                .difference(&current)
                .filter(|key| !owed.contains(*key))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let count = vanished.len();
    closed::owe_vanished(state, &current);
    state
        .pending_results
        .extend(vanished.into_iter().map(|key| PendingResult {
            key,
            closed_at_utc: pass_started,
            asks: 0,
            next_ask_at_utc: pass_started,
        }));
    state.open_items = Some(current);
    state.last_complete_item_pass_utc = Some(pass_started);
    count
}

/// Whether the item list is due: never completed, or its interval has passed.
pub(crate) fn item_pass_due(contract: &SourceContract, state: &State, now: DateTime<Utc>) -> bool {
    state
        .last_complete_item_pass_utc
        .is_none_or(|last| now - last >= chrono::Duration::hours(contract.item_list.every_hours))
}

struct Config {
    base_uri: String,
    service_key: String,
    live_write: bool,
    output_dir: PathBuf,
    state_dir: PathBuf,
    /// The node-exporter textfile directory for the coverage series; none, none written.
    metrics_dir: Option<PathBuf>,
    /// A JSON list of item keys to owe as closed items (root ADR-0542 §3); none, none seeded.
    closed_owed_seed: Option<PathBuf>,
}

impl Config {
    fn from_env(contract: &SourceContract) -> anyhow::Result<Self> {
        let service_key = required_env_value(SERVICE_KEY_ENV)?;
        ensure!(
            !service_key.trim().is_empty(),
            "{SERVICE_KEY_ENV} must not be empty"
        );
        Ok(Self {
            base_uri: optional_env_value(&format!("{PREFIX}_BASE_URI"))?
                .unwrap_or_else(|| contract.base_url.clone())
                .trim_end_matches('/')
                .to_owned(),
            service_key: service_key.trim().to_owned(),
            live_write: matches!(
                optional_env_value(&format!("{PREFIX}_LIVE_WRITE"))?
                    .map(|value| value.trim().to_ascii_lowercase())
                    .as_deref(),
                Some("1" | "true" | "yes")
            ),
            output_dir: PathBuf::from(required_env_value(&format!("{PREFIX}_OUTPUT_DIR"))?),
            state_dir: PathBuf::from(required_env_value(&format!("{PREFIX}_STATE_DIR"))?),
            metrics_dir: optional_env_value(&format!("{PREFIX}_METRICS_DIR"))?
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from),
            closed_owed_seed: optional_env_value(&format!("{PREFIX}_CLOSED_OWED_SEED"))?
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from),
        })
    }
}

/// Sends requests at the service key's adaptive rate within each API's provider quota (root ADR-0629)
/// and keeps every response as a Bronze line.
pub(crate) struct Fetcher<'a> {
    contract: &'a SourceContract,
    http: reqwest::Client,
    base_uri: String,
    service_key: String,
    /// The key's one rate ([`KEY_RATE`]), shared by every API of the run.
    rate: ProviderRate,
    /// The file whose presence asks a 429 wait to yield the key ([`YIELD_ENV`]); whether one did.
    pub(crate) yield_to: Option<PathBuf>,
    pub(crate) yielded: bool,
    pub(crate) lines: BTreeMap<Api, Vec<String>>,
}

/// What one request came to.
pub(crate) enum Sent {
    Answer(Answer),
    /// The API's provider quota is spent for the day, or the API is unreachable this run (root
    /// ADR-0629, addendum 2026-12-02): nothing more is asked of it this run.
    OverBudget,
}

/// A transport failure as one attempt's outcome: a timeout or a lost connection slows the API down
/// (root ADR-0629); anything else ends the request. The URL holds the key, so it is never printed.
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

/// What one data.go.kr call came to (root ADR-0629).
pub(crate) struct GatewayCall {
    /// Requests sent, every retry counted: what the provider's quota counts.
    pub(crate) attempts: u32,
    /// The final answer's HTTP status and body, or why there was none.
    pub(crate) answer: anyhow::Result<(u16, String)>,
    /// The API's answers were lost too many times in a row: the run stops asking it
    /// ([`ProviderRate::unreachable`]); a later run asks it again.
    pub(crate) unreachable: bool,
    /// A 429 wait yielded the key to a queued run of its pool ([`YIELD_ENV`]): the run asks nothing more.
    pub(crate) yielded: bool,
}

/// The one adaptive rate of a run's data.go.kr service key (root ADR-0629, addendum 2026-12-03 b): every
/// operation the run asks with the key shares it, so a 429 from any of them slows all, and a kind asked
/// later starts at the rate the key has learned instead of finding the limit again.
pub(crate) const KEY_RATE: &str = "data_go_kr_service_key";

/// One data.go.kr call at its API's adaptive rate, the one way every data.go.kr collector asks
/// (root ADR-0629): the attempts wait for the API's send token, the gateway's volume answers
/// ([`gateway_throttle`]), a timeout or a lost connection cut the rate and are asked again until the
/// API is unreachable for the run, and the provider's rate-limit fields are recorded. `query` carries the service key; no error prints it.
pub(crate) async fn call_gateway(
    http: &reqwest::Client,
    rate: &ProviderRate,
    label: &str,
    url: &str,
    query: &[(&str, String)],
    yield_to: Option<&Path>,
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
        let response = http
            .get(url)
            .query(query)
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
    // A 429 that is not the quota's answer is the key's per-second limit, shared with whoever else asks with the
    // key (root ADR-0629, addendum 2026-12-04 e): wait it out on the backoff, however long, and ask again. Only
    // the platform's run ceiling bounds it (dagster.yaml run_monitoring).
    let mut yielded = false;
    for wait in 1_u32.. {
        if answer.is_ok() || rate.unreachable() || last_status.load(Ordering::Relaxed) != 429 {
            break;
        }
        // A run of the key's pool is queued (root ADR-0630, its op made the file): the wait and the run end.
        if yield_to.is_some_and(Path::exists) {
            yielded = true;
            break;
        }
        // The rate's own wait on the shared backoff (counted in its evidence as a failure): a collector
        // waits only on its provider's rate (scripts/guard/collectors-wait-only-on-the-provider.py).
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
        yielded,
    }
}

impl<'a> Fetcher<'a> {
    pub(crate) fn new(
        contract: &'a SourceContract,
        base_uri: &str,
        service_key: &str,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            contract,
            http: reqwest::Client::builder()
                .user_agent(contract.user_agent.clone())
                .timeout(Duration::from_secs(contract.request_timeout_seconds))
                .build()
                .context("failed to build the data.go.kr HTTP client")?,
            base_uri: base_uri.trim_end_matches('/').to_owned(),
            service_key: service_key.to_owned(),
            rate: ProviderRate::new(KEY_RATE),
            yield_to: None,
            yielded: false,
            lines: BTreeMap::new(),
        })
    }

    /// Each asked API's rate evidence for the run (root ADR-0629).
    pub(crate) fn rate_evidence(&self) -> Vec<RateEvidence> {
        vec![self.rate.evidence()]
    }

    pub(crate) async fn send(
        &mut self,
        state: &mut State,
        api: Api,
        params: &[(&str, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<Sent> {
        if state.budget.quota_answered.contains(api.name())
            || self.rate.unreachable()
            || self.yielded
        {
            return Ok(Sent::OverBudget);
        }
        let endpoint = self.contract.endpoint(api);
        let mut query = vec![
            ("serviceKey", self.service_key.clone()),
            ("resultType", self.contract.result_type.clone()),
        ];
        query.extend(params.iter().map(|(name, value)| (*name, value.clone())));
        let url = format!("{}{}", self.base_uri, endpoint.path);
        let (http, rate, yield_to) = (&self.http, &self.rate, self.yield_to.as_deref());
        let call = call_gateway(http, rate, api.name(), &url, &query, yield_to).await;
        *state.budget.calls.entry(api.name().to_owned()).or_insert(0) += call.attempts;
        self.yielded |= call.yielded;
        if call.unreachable || call.yielded {
            return Ok(Sent::OverBudget);
        }
        let (status, body) = call.answer?;
        let line = json!({
            "operation": endpoint.operation,
            "request": params.iter().map(|(name, value)| ((*name).to_owned(), JsonValue::from(value.clone()))).collect::<serde_json::Map<_, _>>(),
            "requested_at_utc": now.to_rfc3339(),
            "http_status": status,
            "body": body,
        });
        self.lines
            .entry(api)
            .or_default()
            .push(serde_json::to_string(&line)?);
        let answer = read_answer(&self.contract.result_codes, status, &body)
            .with_context(|| format!("{} {:?}", api.name(), params))?;
        if answer == Answer::QuotaRefused {
            state.budget.quota_answered.insert(api.name().to_owned());
        }
        Ok(Sent::Answer(answer))
    }

    /// Reads every page of one parameter set. `Ok(None)` when the budget or quota stopped it.
    pub(crate) async fn all_pages(
        &mut self,
        state: &mut State,
        api: Api,
        params: &[(&str, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<Option<Vec<JsonValue>>> {
        let page_size = self
            .contract
            .endpoint(api)
            .page_size
            .with_context(|| format!("{} has no page_size", api.name()))?;
        let mut items = Vec::new();
        for page in 1_u64.. {
            let mut paged = params.to_vec();
            paged.push(("pageNo", page.to_string()));
            paged.push(("numOfRows", page_size.to_string()));
            match self.send(state, api, &paged, now).await? {
                Sent::OverBudget | Sent::Answer(Answer::QuotaRefused) => return Ok(None),
                Sent::Answer(Answer::NoData) => return Ok(Some(items)),
                Sent::Answer(Answer::Rows {
                    items: page_items,
                    total,
                }) => {
                    let got = page_items.len();
                    items.extend(page_items);
                    if got == 0 || items.len() as u64 >= total {
                        return Ok(Some(items));
                    }
                }
            }
        }
        Ok(Some(items))
    }
}

fn yyyymmdd(at: DateTime<Utc>, days: i64) -> String {
    (kst_date(at) + chrono::Duration::days(days))
        .format("%Y%m%d")
        .to_string()
}

/// What one run did, for the manifest and the job outcome.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct RunReport {
    pub(crate) item_pass_attempted: bool,
    pub(crate) item_pass_complete: bool,
    pub(crate) open_items: Option<usize>,
    pub(crate) closed_items: usize,
    pub(crate) results_received: usize,
    pub(crate) results_not_yet: usize,
    pub(crate) results_owed: usize,
    /// 물건상세 responses received this run, one per item (root ADR-0339; 00 or 03).
    pub(crate) details_received: usize,
    /// Open items still owed a 물건상세 after this run (budget or an isolated error stopped it).
    pub(crate) details_owed: usize,
    /// 물건상세 requests that errored this run; isolated so they never fail the run.
    pub(crate) details_errored: usize,
    /// Of the details received, those asked again because a round showed a new list digest.
    pub(crate) details_refreshed: usize,
    /// Of the details received, those whose media all landed (marked complete after the media step).
    pub(crate) details_completed: usize,
    /// 물건상세 입찰정보 answers received, errored (isolated) and still owed (root ADR-0340 §3).
    pub(crate) bid_infos_received: usize,
    pub(crate) bid_infos_errored: usize,
    pub(crate) bid_infos_owed: usize,
    /// 공고상세 answers received, errored (isolated), still owed, and complete (attachments landed).
    pub(crate) announcements_received: usize,
    pub(crate) announcements_errored: usize,
    pub(crate) announcements_owed: usize,
    pub(crate) announcements_completed: usize,
    pub(crate) stopped_by_budget: Vec<String>,
    /// The details received, for the media step to settle; not part of the manifest.
    #[serde(skip)]
    pub(crate) fetched: Vec<Fetched>,
    /// The announcement details received: (pbancMngNo, row digest, line), for the media step.
    #[serde(skip)]
    pub(crate) announcements_fetched: Vec<(String, String, usize)>,
    /// The closed items' share of the run (root ADR-0542).
    pub(crate) closed: closed::ClosedReport,
}

/// Runs every due request. Mutates the state only in memory; the caller saves it.
pub(crate) async fn collect(
    contract: &SourceContract,
    fetcher: &mut Fetcher<'_>,
    state: &mut State,
    now: DateTime<Utc>,
) -> anyhow::Result<RunReport> {
    state.roll_budget(now);
    let mut report = RunReport::default();
    let codes = contract.property_codes();
    // The announcements this run's announcement list held (pbancMngNo → row digest), for the
    // 공고상세 step; `None` when the list stopped before its end (root ADR-0340 §3).
    let mut announcements: Option<BTreeMap<String, String>> = Some(BTreeMap::new());

    for api in [Api::AnnouncementList, Api::AnnouncementBidResultList] {
        let endpoint = contract.endpoint(api);
        let item_type = endpoint
            .item_type_code
            .clone()
            .with_context(|| format!("{} has no item_type_code", api.name()))?;
        let window = (
            yyyymmdd(now, -endpoint.opening_window_days_before.unwrap_or(0)),
            yyyymmdd(now, endpoint.opening_window_days_after.unwrap_or(0)),
        );
        for code in &codes {
            let params = [
                ("cltrTypeCd", item_type.clone()),
                ("prptDivCd", code.clone()),
                ("opbdDtStart", window.0.clone()),
                ("opbdDtEnd", window.1.clone()),
            ];
            match fetcher.all_pages(state, api, &params, now).await? {
                Some(items) => {
                    if let (Api::AnnouncementList, Some(held)) = (api, announcements.as_mut()) {
                        for item in &items {
                            if let Some(number) = item["pbancMngNo"].as_str().map(str::trim) {
                                if !number.is_empty() {
                                    held.insert(number.to_owned(), row_digest(item));
                                }
                            }
                        }
                    }
                }
                None => {
                    if api == Api::AnnouncementList {
                        announcements = None;
                    }
                    report.stopped_by_budget.push(api.name().to_owned());
                    break;
                }
            }
        }
    }

    if item_pass_due(contract, state, now) {
        report.item_pass_attempted = true;
        let mut keys = BTreeSet::new();
        let mut listed = BTreeMap::new();
        let mut complete = true;
        'pass: for code in &codes {
            for flag in &contract.item_list.private_contract_flags {
                let params = [("prptDivCd", code.clone()), ("pvctTrgtYn", flag.clone())];
                match fetcher
                    .all_pages(state, Api::ItemList, &params, now)
                    .await?
                {
                    Some(items) => {
                        for item in &items {
                            let key = item_key(item)?;
                            listed.insert(key.clone(), listed_of(&contract.item_detail, item));
                            keys.insert(key);
                        }
                    }
                    None => {
                        complete = false;
                        report
                            .stopped_by_budget
                            .push(Api::ItemList.name().to_owned());
                        break 'pass;
                    }
                }
            }
        }
        if complete {
            report.item_pass_complete = true;
            report.open_items = Some(keys.len());
            report.closed_items = close_vanished(state, keys, now);
            state.listed = listed;
        }
    }

    let retry_after =
        chrono::Duration::hours(contract.item_bid_result.retry_after_hours.unwrap_or(24));
    let max_asks = contract.item_bid_result.max_asks.unwrap_or(1);
    state
        .pending_results
        .sort_by_key(|pending| pending.closed_at_utc);
    // At most this many bid-result asks per run, so a large owed backlog drains over many runs
    // instead of one run walking thousands and exceeding the job's time limit (incident
    // 2026-10-26: ~7,600 owed × 0.5s blew past the limit after the daily budget reset).
    let per_run = contract
        .item_bid_result
        .per_run_limit
        .map_or(usize::MAX, |limit| limit as usize);
    let mut asked = 0usize;
    let mut kept = Vec::with_capacity(state.pending_results.len());
    let mut stopped = false;
    for mut pending in std::mem::take(&mut state.pending_results) {
        if stopped || asked >= per_run || pending.next_ask_at_utc > now {
            kept.push(pending);
            continue;
        }
        let params = [
            ("cltrMngNo", pending.key.cltr_mng_no.clone()),
            ("pbctCdtnNo", pending.key.pbct_cdtn_no.to_string()),
        ];
        match fetcher
            .send(state, Api::ItemBidResult, &params, now)
            .await?
        {
            Sent::OverBudget | Sent::Answer(Answer::QuotaRefused) => {
                stopped = true;
                report
                    .stopped_by_budget
                    .push(Api::ItemBidResult.name().to_owned());
                kept.push(pending);
            }
            Sent::Answer(Answer::Rows { .. }) => {
                asked += 1;
                report.results_received += 1;
            }
            Sent::Answer(Answer::NoData) => {
                asked += 1;
                pending.asks += 1;
                if pending.asks >= max_asks {
                    state.results_given_up += 1;
                } else {
                    pending.next_ask_at_utc = now + retry_after;
                    report.results_not_yet += 1;
                    kept.push(pending);
                }
            }
        }
    }
    state.pending_results = kept;
    report.results_owed = state.pending_results.len();

    // 물건상세 (getRlstDtlInf2, ADR-0296 §1 / ADR-0297): the full detail of each open ITEM owed one
    // (never complete, or a round shows a list digest it was not complete at), asked once through its
    // earliest-closing round, in the order of root ADR-0330 §2 (per item: root ADR-0339 §1), within the
    // item-detail daily budget. The response's media is mirrored by `run` after this; an item is
    // marked complete only once its media all landed (`settle_details`). A detail failure is isolated
    // — counted and the loop stops, but the run still succeeds — so a detail problem (a wrong path, a
    // provider hiccup) never breaks item-list or result collection.
    if let Some(open) = state.open_items.clone() {
        state.details.retain(|key, _| open.contains(key));
        let listed_items = open
            .iter()
            .map(|key| key.cltr_mng_no.as_str())
            .collect::<BTreeSet<_>>();
        state
            .items
            .retain(|cltr, _| listed_items.contains(cltr.as_str()));
        state
            .photos_landed
            .retain(|cltr, _| listed_items.contains(cltr.as_str()));
        // Only a bounded slice of the owed details per run, so the run finishes within the job's
        // time limit (the full backfill is spread over many runs). Without this the loop walks every
        // open item in one run and the job times out before persisting anything (incident 2026-10-26).
        let per_run = contract
            .item_detail
            .per_run_limit
            .map_or(usize::MAX, |limit| limit as usize);
        let owed = owed_details(state, &open, now);
        let owed_total = owed.len();
        for Owed { key, seen, refresh } in owed.into_iter().take(per_run) {
            let params = [
                ("cltrMngNo", key.cltr_mng_no.clone()),
                ("pbctCdtnNo", key.pbct_cdtn_no.to_string()),
            ];
            match fetcher.send(state, Api::ItemDetail, &params, now).await {
                Ok(Sent::OverBudget | Sent::Answer(Answer::QuotaRefused)) => {
                    report
                        .stopped_by_budget
                        .push(Api::ItemDetail.name().to_owned());
                    break;
                }
                // 00 rows or 03 no-data: the provider answered and the line is in Bronze; the media
                // step settles whether the condition is complete.
                Ok(Sent::Answer(Answer::Rows { .. } | Answer::NoData)) => {
                    let line = fetcher
                        .lines
                        .get(&Api::ItemDetail)
                        .map_or(0, |lines| lines.len().saturating_sub(1));
                    report.details_received += 1;
                    report.details_refreshed += usize::from(refresh);
                    report.fetched.push(Fetched {
                        key,
                        seen,
                        refresh,
                        line,
                    });
                }
                Err(error) => {
                    // The request's raw body was already kept as a Bronze line; stop so a broken
                    // endpoint does not spend the day's budget, and let the run still succeed.
                    report.details_errored += 1;
                    tracing::warn!(error = %error, "Onbid item detail fetch failed; isolated from the run");
                    break;
                }
            }
        }
        // Not counting this run's; `run` adds back those whose media did not all land.
        report.details_owed = owed_total - report.details_received;
        closed::collect_closed_details(
            fetcher,
            state,
            &open,
            per_run.saturating_sub(report.details_received),
            now,
            &mut report,
        )
        .await;

        follow_ups::collect_bid_infos(contract, fetcher, state, &open, now, &mut report).await;
    }

    if let Some(held) = announcements {
        follow_ups::collect_announcement_details(contract, fetcher, state, held, now, &mut report)
            .await;
    }

    report.stopped_by_budget.dedup();
    Ok(report)
}

/// Where one run's wall time went, in seconds (root ADR-0629 run evidence): the API calls, the two
/// media steps (downloads only, root ADR-0634) and the Bronze commits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Phases {
    pub(crate) api_calls_seconds: f64,
    pub(crate) item_media_seconds: f64,
    pub(crate) announcement_media_seconds: f64,
    pub(crate) persist_seconds: f64,
    pub(crate) total_seconds: f64,
}

/// Prints the run's evidence as one grep-able line (the manifest is deleted after a successful run).
fn print_evidence(phases: &Phases, rates: &[RateEvidence]) {
    println!(
        "onbid-run-evidence-json {}",
        json!({"phases": phases, "rates": rates})
    );
}

/// The run's id and every object's `source_snapshot_id`: when the run started.
pub(crate) fn run_id(at: DateTime<Utc>) -> String {
    at.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Collects every due request into Bronze and writes the run's manifest.
///
/// # Errors
/// Returns an error when the configuration is invalid, the provider refuses a request, a Bronze
/// commit fails, or the manifest or state cannot be written.
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    let now = Utc::now();
    std::fs::create_dir_all(&config.output_dir)
        .with_context(|| format!("failed to create {}", config.output_dir.display()))?;
    std::fs::create_dir_all(&config.state_dir)
        .with_context(|| format!("failed to create {}", config.state_dir.display()))?;
    let state_path = config.state_dir.join("state.json");
    let mut state = State::load(&state_path)?;
    // Root ADR-0542 §3: the closed items from before the collector kept them, once.
    let seeded = closed::load_seed(&mut state, config.closed_owed_seed.as_deref())?;
    let mut fetcher = Fetcher::new(&contract, &config.base_uri, &config.service_key)?;
    fetcher.rate = ProviderRate::resume(KEY_RATE, state.pace);
    fetcher.yield_to = optional_env_value(YIELD_ENV)?.map(PathBuf::from);
    let run_started = std::time::Instant::now();
    let collected = collect(&contract, &mut fetcher, &mut state, now).await;
    let mut phases = Phases {
        api_calls_seconds: run_started.elapsed().as_secs_f64(),
        ..Phases::default()
    };
    let mut report = match collected {
        Ok(report) => report,
        Err(error) => {
            phases.total_seconds = phases.api_calls_seconds;
            print_evidence(&phases, &fetcher.rate_evidence());
            // The calls were spent; only the counts are kept, so the next run asks again. The
            // state as it stood is read again here, on the failure only, instead of a second copy
            // of it being held through every run.
            let budget = std::mem::take(&mut state.budget);
            drop(state);
            let mut spent = State::load(&state_path)?;
            closed::load_seed(&mut spent, config.closed_owed_seed.as_deref())?;
            spent.budget = budget;
            spent.save(&state_path)?;
            return Err(error);
        }
    };

    report.closed.seeded = seeded;
    let mut objects = Vec::new();
    let mut media_report: Option<crate::onbid_media::MediaReport> = None;
    let mut announcement_media_report: Option<crate::onbid_media::MediaReport> = None;
    if config.live_write {
        live_write_target_preflight().context("Onbid collection live-write preflight failed")?;
        let pool = ledger_pool::connect(&required_env_value("DATABASE_URL")?)
            .await
            .context("failed to connect to the database for Onbid collection")?;
        let uow = PgBronzeIngestUnitOfWork::new(pool);
        let storage = live_write_bronze_object_storage_from_env()
            .await
            .context("failed to configure object storage for Onbid collection")?;
        // Media are sent from disk through the streaming port (no file held whole).
        let streaming = live_write_bronze_streaming_object_storage_from_env()
            .await
            .context("failed to configure streaming storage for Onbid collection")?;
        let media_store = crate::media_store::MediaStore {
            head: storage.as_ref(),
            stream: streaming.as_ref(),
        };
        // ADR-0296 §2 / ADR-0297: mirror this run's 물건상세 photos & appraisal attachments to the
        // shared content-addressed store, using the just-fetched (fresh, not-yet-expired) URLs, and
        // rewrite the detail lines to point at each stored blob by hash (root ADR-0290 §7) so the
        // detail Bronze object persisted below carries the sha256 refs the Silver photo loader reads.
        // Done BEFORE persist so those refs land in Bronze. The whole step is isolated — a client-build
        // or download failure is logged, leaves the detail lines unchanged, and never fails the run.
        let http = reqwest::Client::builder()
            .user_agent(contract.user_agent.clone())
            .timeout(Duration::from_secs(contract.media.download_timeout_seconds))
            .build();
        let mut settings = crate::onbid_media::MirrorSettings {
            object_prefix: &contract.media.object_prefix,
            url_host: &contract.media.url_host,
            max_file_bytes: contract.media.max_file_bytes,
            daily_limit: contract.media.daily_download_limit,
            per_run_limit: contract.media.per_run_limit,
            concurrency: contract.media.concurrency,
            deadline: std::time::Instant::now()
                + Duration::from_secs(contract.media.run_time_budget_seconds),
            fields: &contract.media.fields,
        };
        let item_media_started = std::time::Instant::now();
        if let Some(detail_lines) = fetcher.lines.get(&Api::ItemDetail).cloned() {
            match &http {
                Ok(http) => {
                    let mut revalidate = vec![false; detail_lines.len()];
                    for fetched in report.fetched.iter().filter(|fetched| fetched.refresh) {
                        if let Some(flag) = revalidate.get_mut(fetched.line) {
                            *flag = true;
                        }
                    }
                    let before = state.budget.media_downloads;
                    let mirrored = crate::onbid_media::mirror_detail_lines(
                        &detail_lines,
                        &revalidate,
                        &mut state.media,
                        &settings,
                        state.budget.media_downloads,
                        media_store,
                        http,
                    )
                    .await;
                    state.budget.media_downloads = mirrored.downloads_today;
                    // The announcements' attachments share this run's download cap.
                    settings.per_run_limit = settings
                        .per_run_limit
                        .saturating_sub(mirrored.downloads_today.saturating_sub(before));
                    report.details_completed =
                        settle_details(&mut state, &report.fetched, &mirrored.outcomes);
                    closed::settle_closed(&mut state, &mut report.closed, &mirrored.outcomes);
                    report.details_owed += report.details_received - report.details_completed;
                    media_report = Some(mirrored.report);
                    fetcher.lines.insert(Api::ItemDetail, mirrored.lines);
                }
                Err(error) => {
                    tracing::warn!(error = %error, "onbid media HTTP client build failed; skipping media");
                }
            }
        }
        phases.item_media_seconds = item_media_started.elapsed().as_secs_f64();
        let announcement_media_started = std::time::Instant::now();
        // 공고상세 attachments (root ADR-0340 §4): the same store and rules, within what is left of
        // this run's caps and time budget; an announcement is complete once its attachments landed.
        if let (Some(lines), Ok(http)) =
            (fetcher.lines.get(&Api::AnnouncementDetail).cloned(), &http)
        {
            let mirrored = crate::onbid_media::mirror_detail_lines(
                &lines,
                &vec![false; lines.len()],
                &mut state.media,
                &settings,
                state.budget.media_downloads,
                media_store,
                http,
            )
            .await;
            state.budget.media_downloads = mirrored.downloads_today;
            report.announcements_completed = settle_announcements(
                &mut state,
                &report.announcements_fetched,
                &mirrored.outcomes,
            );
            report.announcements_owed +=
                report.announcements_received - report.announcements_completed;
            announcement_media_report = Some(mirrored.report);
            fetcher
                .lines
                .insert(Api::AnnouncementDetail, mirrored.lines);
        }
        phases.announcement_media_seconds = announcement_media_started.elapsed().as_secs_f64();
        let persist_started = std::time::Instant::now();
        for (api, lines) in &fetcher.lines {
            objects.push(
                persist(
                    &contract,
                    &config.output_dir,
                    *api,
                    lines,
                    now,
                    Some((&uow, storage.as_ref())),
                )
                .await?,
            );
        }
        phases.persist_seconds = persist_started.elapsed().as_secs_f64();
    } else {
        for (api, lines) in &fetcher.lines {
            objects.push(
                persist::<PgBronzeIngestUnitOfWork, dyn ObjectStorageService>(
                    &contract,
                    &config.output_dir,
                    *api,
                    lines,
                    now,
                    None,
                )
                .await?,
            );
        }
    }
    phases.total_seconds = run_started.elapsed().as_secs_f64();
    let rates = fetcher.rate_evidence();
    let manifest = json!({
        "schema_version": MANIFEST_SCHEMA,
        "source_snapshot_id": run_id(now),
        "collected_at_utc": now.to_rfc3339(),
        "live_write": config.live_write,
        "report": report,
        "calls": state.budget.calls,
        "phases": phases,
        "rates": rates,
        "parked_until": parked_until(&state.budget.quota_answered, now),
        "media": media_report,
        "announcement_media": announcement_media_report,
        "objects": objects,
    });
    write_json_file(&config.output_dir.join("manifest.json"), &manifest)?;
    // Saved only after every object landed: a failed commit leaves the state as it was, so the
    // next run asks the same item results again.
    if config.live_write {
        prune_media_memo(&mut state);
        state.pace = fetcher.rate.learned().or(state.pace);
        state.save(&state_path)?;
        if let Some(dir) = &config.metrics_dir {
            // A metrics write never fails the run; a stale file pages on its own (the rule's age check).
            let mut coverage = Coverage::of(&state, now);
            if let Some(media) = &media_report {
                coverage.originals_attempted = media.originals_attempted;
                coverage.originals_rule_mismatched = media.originals_rule_mismatched;
            }
            if let Err(error) = write_metrics(dir, &coverage, &rates, now) {
                tracing::warn!(error = %error, "Onbid coverage metrics were not written");
            }
        }
    }
    tracing::info!(
        live_write = config.live_write,
        objects = objects.len(),
        item_pass_complete = report.item_pass_complete,
        results_received = report.results_received,
        details_received = report.details_received,
        media_downloaded = media_report.as_ref().map_or(0, |media| media.downloaded),
        media_bytes = media_report.as_ref().map_or(0, |media| media.bytes_stored),
        "Onbid collection succeeded"
    );
    // A durable, grep-able line so the first collection's real photo volume is readable from the
    // persistent run.log (the manifest is deleted after a successful run): this is the measurement
    // that sizes ADR-0296 Stage B before `media.daily_download_limit` is raised.
    if let Some(media) = &media_report {
        println!(
            "onbid-media-summary-json {}",
            serde_json::to_string(media).unwrap_or_default()
        );
    }
    print_evidence(&phases, &rates);
    let day = &state.budget.quota_answered;
    let written = objects.iter().any(|object| object.written);
    if all_parked(
        // The APIs asked today, and those parked before they were asked (one key rate: the rates are one).
        state.budget.calls.keys().chain(day).map(String::as_str),
        day,
        written,
    ) {
        return Err(foundation_publisher_core::provider_outcome::Stopped(format!(
            "every Onbid API of this run is parked until {} (quota spent); nothing landed (root ADR-0629)",
            quota_reset(now).to_rfc3339()
        ))
        .into());
    }
    foundation_publisher_core::pipes::outcome_warned(
        if written { "changed" } else { "unchanged" },
        Some(&json!({
            "phases": phases,
            "calls": state.budget.calls,
            "rates": rates,
            "parked_until": parked_until(day, now),
            "yielded": fetcher.yielded,
        })),
        run_warning(day, fetcher.yielded, now, &rates).as_deref(),
    );
    Ok(())
}

mod coverage;
mod media_contract;
pub(crate) use media_contract::{Media, MediaFields, OriginalRule};
mod bronze;
pub(crate) use bronze::persist;
mod closed;
mod parked;
use parked::WINDOW;
pub(crate) use parked::{all_parked, parked_until, quota_reset, run_warning, YIELD_ENV};
mod follow_ups;
#[cfg(test)]
pub(crate) use coverage::{kst14, kst14_of, MEDIA_FIELDS};
use coverage::{listed_of, prune_media_memo, write_metrics};
pub(crate) use coverage::{
    owed_bid_infos, owed_details, settle_details, Coverage, Fetched, LineOutcome, Owed,
};
use follow_ups::row_digest;
pub(crate) use follow_ups::settle_announcements;

#[cfg(test)]
mod tests;
