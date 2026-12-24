//! Temporary: the old 온비드 collector beside the engine's, as it stood, without its configuration and state file.
#![allow(dead_code)]

use anyhow::{ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use outbound_http_infrastructure::ApiRates;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use crate::data_go_kr::{call_gateway, kst_date, read_answer, Answer, ResultCodes, KST_HOURS};

/// `datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json`, as compiled in.
pub(crate) const CONTRACT_JSON: &str = include_str!("old/old-contract.json");
const PROVIDER: &str = "data.go.kr";
/// The four APIs, by the contract's names for them.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Api {
    AnnouncementList,
    AnnouncementBidResultList,
    ItemList,
    ItemBidResult,
    /// 물건상세 (getRlstDtlInf2): the open item conditions' full detail, incl. photo/attachment URLs.
    ItemDetail,
    /// 물건상세 입찰정보 (getCltrBidInf2): once per open item.
    ItemBidInfo,
    /// 공고상세 (getPbancDtlInf2): once per listed announcement.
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
    /// owed again.
    #[serde(default)]
    pub(crate) refresh_on_list_fields: Vec<String>,
    /// item_detail: the list-row field holding the round's bid end (KST `yyyyMMddHHmm[ss]`), the
    /// order details are owed in.
    #[serde(default)]
    pub(crate) bid_end_field: Option<String>,
    pub(crate) every_hours: i64,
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
    /// Any other HTTP 429 is waited out ([`call_gateway`]). The field was
    /// `quota_refused`, which also held such 429s under the day's rule (2026-12-03); a state that still has it
    /// loads without them.
    #[serde(default)]
    pub(crate) quota_answered: BTreeSet<String>,
    /// 물건상세 media downloads attempted on this KST day, bounded by the contract's
    /// `media.daily_download_limit`.
    #[serde(default)]
    pub(crate) media_downloads: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    #[serde(default)]
    pub(crate) budget: Budget,
    /// Each API's limit, learned for the next run. The field was
    /// `pace`, the key's one rate; a state that still has it loads without it.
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
    /// What the last complete item pass said about each open condition.
    #[serde(default, with = "keyed")]
    pub(crate) listed: BTreeMap<ItemKey, Listed>,
    /// The per-round marks, read only to be folded into `items` and
    /// then empty. (The earlier `detailed` set is not read at all.)
    #[serde(default, with = "keyed", skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) details: BTreeMap<ItemKey, DetailMark>,
    /// Open items (`cltrMngNo`) whose 물건상세 was fetched AND whose media all landed (per item):
    /// the media belong to the item, so one detail serves every round of it.
    /// Pruned each run to the still-listed items.
    #[serde(default)]
    pub(crate) items: BTreeMap<String, ItemMark>,
    /// Open items not yet complete whose photos all landed (only appraisals owed), with the list
    /// digests they were fetched at: asked after every item still owed photos. Pruned like
    /// `items`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) photos_landed: BTreeMap<String, ItemMark>,
    /// Items that left the list before their 물건상세 landed → asks so far
    /// (`closed.rs`). Not pruned by the list: that is what they left.
    #[serde(default, with = "keyed", skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) closed_owed: BTreeMap<ItemKey, u32>,
    /// Open items whose 물건상세 입찰정보 was received: the same unit and the same
    /// "changed" rule as `items`, without media. Pruned each run to the still-listed items.
    #[serde(default)]
    pub(crate) bid_infos: BTreeMap<String, ItemMark>,
    /// Announcements (`pbancMngNo`) whose 공고상세 was received and whose attachments all landed, with
    /// the digest of the announcement-list row they were fetched at. Pruned to the
    /// announcements a complete announcement list still holds.
    #[serde(default)]
    pub(crate) announcements: BTreeMap<String, String>,
    /// Media URL → its stored blob, for the open items only: a URL already stored is not
    /// downloaded again.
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

/// A condition whose detail and media were complete (the per-round mark).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DetailMark {
    /// The list digest it was fetched at; empty when fetched before the item list was read.
    pub(crate) digest: String,
    /// Photos stored for it.
    pub(crate) photos: u32,
}

/// An item whose detail and media are complete.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ItemMark {
    /// The list digests its rounds showed when it was fetched; empty when fetched before the item
    /// list was read. A round showing a digest outside this set makes the item owed again.
    pub(crate) seen: BTreeSet<String>,
    /// Photos stored for it.
    pub(crate) photos: u32,
    /// Of those, the photos whose original is stored too; 0 in a mark written before.
    #[serde(default)]
    pub(crate) originals: u32,
    /// The media fields its detail was mirrored under (`coverage::MEDIA_FIELDS`); an item completed
    /// under fewer is fetched once more, without re-downloading what is stored.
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
    /// The received file this one is the display master of; absent before it.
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

impl State {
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
/// ended. Added to the owed results once each (and to the closed items).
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

/// Sends requests at each API's adaptive rate within its provider quota and keeps
/// every response as a Bronze line.
pub(crate) struct Fetcher<'a> {
    contract: &'a SourceContract,
    http: reqwest::Client,
    base_uri: String,
    service_key: String,
    /// One rate per API of the key.
    pub(crate) rates: ApiRates,
    pub(crate) lines: BTreeMap<Api, Vec<String>>,
}

/// What one request came to.
pub(crate) enum Sent {
    Answer(Answer),
    /// The API's provider quota is spent for the day, or the API is unreachable this run:
    /// nothing more is asked of it this run.
    OverBudget,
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
            rates: ApiRates::default(),
            lines: BTreeMap::new(),
        })
    }

    pub(crate) async fn send(
        &mut self,
        state: &mut State,
        api: Api,
        params: &[(&str, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<Sent> {
        if state.budget.quota_answered.contains(api.name()) || self.rates.unreachable(api.name()) {
            return Ok(Sent::OverBudget);
        }
        let endpoint = self.contract.endpoint(api);
        let mut query = vec![
            ("serviceKey", self.service_key.clone()),
            ("resultType", self.contract.result_type.clone()),
        ];
        query.extend(params.iter().map(|(name, value)| (*name, value.clone())));
        let url = format!("{}{}", self.base_uri, endpoint.path);
        let request = self.http.get(url).query(&query);
        let rate = self.rates.rate(api.name());
        let call = call_gateway(rate, api.name(), &request).await;
        *state.budget.calls.entry(api.name().to_owned()).or_insert(0) += call.attempts;
        if call.unreachable {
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

    /// Reads every page of one parameter set. `Ok(None)` when the budget or quota stopped it. An error
    /// when the pages hold other than the provider counted: an item left out reads as one that ended. The
    /// count may grow meanwhile; when it shrinks, an item moved onto a page already read, unseen.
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
        let mut counted = 0;
        for page in 1_u64.. {
            let mut paged = params.to_vec();
            paged.push(("pageNo", page.to_string()));
            paged.push(("numOfRows", page_size.to_string()));
            match self.send(state, api, &paged, now).await? {
                Sent::OverBudget | Sent::Answer(Answer::QuotaRefused) => return Ok(None),
                Sent::Answer(Answer::NoData) => {
                    ensure!(
                        page == 1,
                        "{} {params:?}: page {page} says no data after {} of {counted} items",
                        api.name(),
                        items.len()
                    );
                    return Ok(Some(items));
                }
                Sent::Answer(Answer::Rows {
                    items: page_items,
                    total,
                }) => {
                    ensure!(
                        total >= counted,
                        "{} {params:?}: the provider counted {counted} items, then {total} at page {page}",
                        api.name()
                    );
                    counted = total;
                    let got = page_items.len();
                    items.extend(page_items);
                    if got == 0 || items.len() as u64 >= total {
                        ensure!(
                            items.len() as u64 == total,
                            "{} {params:?}: {} items on the pages, the provider counted {total}",
                            api.name(),
                            items.len()
                        );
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
    /// 물건상세 responses received this run, one per item (00 or 03).
    pub(crate) details_received: usize,
    /// Open items still owed a 물건상세 after this run (budget or an isolated error stopped it).
    pub(crate) details_owed: usize,
    /// 물건상세 requests that errored this run; isolated so they never fail the run.
    pub(crate) details_errored: usize,
    /// Of the details received, those asked again because a round showed a new list digest.
    pub(crate) details_refreshed: usize,
    /// Of the details received, those whose media all landed (marked complete after the media step).
    pub(crate) details_completed: usize,
    /// 물건상세 입찰정보 answers received, errored (isolated) and still owed.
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
    /// The closed items' share of the run.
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
    // 공고상세 step; `None` when the list stopped before its end.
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

    // 물건상세 (getRlstDtlInf2): the full detail of each open ITEM owed one (never complete, or a round
    // shows a list digest it was not complete at), asked once through its earliest-closing round, in
    // the per-item order, within the item-detail daily budget.
    // The response's media is mirrored by `run` after this; an item is marked complete only once its
    // media all landed (`settle_details`). A detail failure is isolated — counted and the loop stops,
    // but the run still succeeds — so a detail problem (a wrong path, a provider hiccup) never breaks
    // item-list or result collection.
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

mod bronze;
mod closed;
mod coverage;
mod follow_ups;
mod media_contract;
mod onbid_media;
use coverage::{
    listed_of, owed_bid_infos, owed_details, prune_media_memo, settle_details, Fetched,
    LineOutcome, Owed,
};
use follow_ups::{row_digest, settle_announcements};
use media_contract::{Media, MediaFields, OriginalRule};

/// The live path of the old `run`, in its order, with the state kept in memory.
pub(crate) async fn run_old(
    state: &mut State,
    base_uri: &str,
    now: DateTime<Utc>,
    ledger: &crate::recording_ledger::RecordingLedger,
    storage: &foundation_outbox::FileObjectStorage,
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let mut fetcher = Fetcher::new(&contract, base_uri, "the-key")?;
    let mut report = collect(&contract, &mut fetcher, state, now).await?;
    let store = crate::media_store::MediaStore::of(storage);
    let http = reqwest::Client::builder()
        .user_agent(contract.user_agent.clone())
        .timeout(Duration::from_secs(contract.media.download_timeout_seconds))
        .build()?;
    let mut settings = onbid_media::MirrorSettings {
        object_prefix: &contract.media.object_prefix,
        url_host: "127.0.0.1",
        max_file_bytes: contract.media.max_file_bytes,
        daily_limit: contract.media.daily_download_limit,
        per_run_limit: contract.media.per_run_limit,
        concurrency: contract.media.concurrency,
        deadline: std::time::Instant::now()
            + Duration::from_secs(contract.media.run_time_budget_seconds),
        fields: &contract.media.fields,
    };
    if let Some(lines) = fetcher.lines.get(&Api::ItemDetail).cloned() {
        let mut revalidate = vec![false; lines.len()];
        for fetched in report.fetched.iter().filter(|fetched| fetched.refresh) {
            revalidate[fetched.line] = true;
        }
        let before = state.budget.media_downloads;
        let mirrored = onbid_media::mirror_detail_lines(
            &lines,
            &revalidate,
            &mut state.media,
            &settings,
            before,
            store,
            &http,
        )
        .await;
        state.budget.media_downloads = mirrored.downloads_today;
        settings.per_run_limit -= mirrored.downloads_today - before;
        settle_details(state, &report.fetched, &mirrored.outcomes);
        closed::settle_closed(state, &mut report.closed, &mirrored.outcomes);
        fetcher.lines.insert(Api::ItemDetail, mirrored.lines);
    }
    if let Some(lines) = fetcher.lines.get(&Api::AnnouncementDetail).cloned() {
        let mirrored = onbid_media::mirror_detail_lines(
            &lines,
            &vec![false; lines.len()],
            &mut state.media,
            &settings,
            state.budget.media_downloads,
            store,
            &http,
        )
        .await;
        state.budget.media_downloads = mirrored.downloads_today;
        settle_announcements(state, &report.announcements_fetched, &mirrored.outcomes);
        fetcher
            .lines
            .insert(Api::AnnouncementDetail, mirrored.lines);
    }
    for (api, lines) in &fetcher.lines {
        let object = bronze::persist(
            &contract,
            std::path::Path::new("unused"),
            *api,
            lines,
            now,
            Some((ledger, storage)),
        )
        .await?;
        ensure!(object.written, "{}", object.object_key);
    }
    prune_media_memo(state);
    Ok(())
}
