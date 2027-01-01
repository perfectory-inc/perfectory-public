//! 차세대 온비드 (KAMCO), seven open APIs of the portal: three lists read whole every run, and four that answer for one
//! round, item or announcement of a list, asked once and again when the provider changes it.
//!
//! What is owed is read from Bronze alone: every answer's line says what was asked, so [`rule`] makes what was seen of
//! each round, item and announcement from the landed objects. A round is one `(cltrMngNo, pbctCdtnNo)`; its photos,
//! appraisals and bid information belong to the item, so one answer serves all of its rounds.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use collection_domain::CollectionError;
use foundation_shared_kernel::{settings, ObjectKeyPrefix};
use serde::Deserialize;
use serde_json::Value as JsonValue;
use sha2::{Digest as _, Sha256};

use crate::{
    bronze::Bronze,
    data_go_kr::{kst_date, read_answer, Answer, OpenApi, ResultCodes, KST_HOURS},
    http::Http,
    received::Rule,
    seen::{Seen, Told},
    source::{Source, Task, Whole},
    spec::{Answers, Dataset, Mode, Spec},
};

mod media;
use media::Media;

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/data-go-kr-onbid/source.yaml");

/// What the Silver load reads of the same answers, and the media store's place.
pub const CONTRACT: &str =
    include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json");

/// `cltrTypeCd` of real estate.
const REAL_ESTATE: &str = "0001";

/// The most answers of one object: what a run that is cut short loses at most.
const ANSWERS_PER_OBJECT: usize = 2_000;

/// How many answers of an object may fail before the rest of it is left: an API that refuses everything is not asked for all.
const FAILURES_PER_OBJECT: usize = 3;

/// How often one version of an item, or one closed round, is asked while the provider's answer is not whole.
const ASKS: u32 = 3;

/// What both sides read of the contract.
#[derive(Deserialize)]
struct Contract {
    result_codes: ResultCodes,
    property_division_codes: BTreeMap<String, JsonValue>,
    item_list: ItemList,
    media: media::Contract,
}

#[derive(Deserialize)]
struct ItemList {
    private_contract_flags: Vec<String>,
}

impl Contract {
    fn compiled() -> anyhow::Result<Self> {
        serde_json::from_str(CONTRACT).context("data-go-kr-onbid.contract.json")
    }

    fn property_codes(&self) -> impl Iterator<Item = &String> {
        self.property_division_codes
            .keys()
            .filter(|code| !code.starts_with('$'))
    }

    /// Every combination the item list is asked for.
    fn combinations(&self) -> Vec<(String, String)> {
        self.property_codes()
            .flat_map(|code| {
                let flags = &self.item_list.private_contract_flags;
                flags.iter().map(|flag| (code.clone(), flag.clone()))
            })
            .collect()
    }

    /// What one line was asked and answered; none when the provider refused it.
    fn answered(&self, line: &JsonValue) -> Option<Answer> {
        let status = line["http_status"].as_u64()?.try_into().ok()?;
        read_answer(&self.result_codes, status, line["body"].as_str()?).ok()
    }
}

/// Where the media store, which every source's files go to, keeps them.
///
/// # Errors
/// The contract does not read.
pub fn media_prefix() -> anyhow::Result<ObjectKeyPrefix> {
    Contract::compiled()?.media.prefix()
}

/// What a request says.
type Ask = Vec<(&'static str, String)>;

/// The source of `dataset`: `seen` is what it gave before, `listed` what the list it is asked for gave.
///
/// # Errors
/// The dataset is no API of this source, or the key is not set.
pub fn of_dataset(
    spec: &Spec,
    dataset: &Dataset,
    seen: &Seen,
    listed: Option<&Seen>,
    at: DateTime<Utc>,
) -> anyhow::Result<Vec<Box<dyn Source>>> {
    let key = settings::required("DATA_GO_KR_SERVICE_KEY")?;
    let api = Api::of(spec, dataset, seen, listed, at, key.trim())?;
    Ok(vec![Box::new(api)])
}

struct Api {
    api: OpenApi,
    /// The rows of a page, for a list.
    page_rows: Option<u64>,
    asks: Vec<Ask>,
    media: Option<Media>,
}

impl Api {
    fn of(
        spec: &Spec,
        dataset: &Dataset,
        seen: &Seen,
        listed: Option<&Seen>,
        at: DateTime<Utc>,
        key: &str,
    ) -> anyhow::Result<Self> {
        let Mode::Answers(answers) = &dataset.mode else {
            bail!("{} is no API", dataset.slug);
        };
        let contract = Contract::compiled()?;
        let of_list = || listed.with_context(|| format!("{} is asked of a list", dataset.slug));
        let (asks, has_media) = match answers.file.as_str() {
            "item-list" => (item_lists(&contract), false),
            "announcement-list" | "announcement-bid-result-list" => {
                (announcement_lists(&contract, answers, seen, at)?, false)
            }
            "item-bid-result" => (results_owed(of_list()?, seen, at), false),
            "item-bid-info" => (items_owed(of_list()?, seen, at), false),
            "item-detail" => {
                let mut asks = items_owed(of_list()?, seen, at);
                asks.extend(closed_items_owed(of_list()?, seen));
                (asks, true)
            }
            "announcement-detail" => (announcements_owed(of_list()?, seen), true),
            other => bail!("온비드 has no {other}"),
        };
        Ok(Self {
            api: OpenApi::new(
                &answers.path,
                contract.result_codes,
                key.to_owned(),
                [("resultType", "json".to_owned())],
            ),
            page_rows: answers.page_rows,
            asks,
            media: has_media
                .then(|| Media::of(spec, contract.media))
                .transpose()?,
        })
    }

    /// Answers one of [`Self::asks`]; the files it names are stored first and the line names them.
    async fn one(&self, ask: &Ask, http: &Http, out: &Bronze<'_>) -> anyhow::Result<String> {
        let (_, line) = self.api.ask(ask, out.at(), http).await?;
        let Some(media) = &self.media else {
            return Ok(line);
        };
        let store = out.media.context("there is no store for the media")?;
        Ok(media.stored(&line, &out.seen, store).await.unwrap_or(line))
    }
}

#[async_trait]
impl Source for Api {
    async fn plan(&self, _held: &Bronze<'_>, _http: &Http) -> anyhow::Result<Vec<Task>> {
        let objects = if self.page_rows.is_some() {
            1
        } else {
            self.asks.len().div_ceil(ANSWERS_PER_OBJECT)
        };
        Ok((0..objects).map(|n| Task(n.to_string())).collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let mut lines = Vec::new();
        if let Some(rows) = self.page_rows {
            let mut parts = Vec::new();
            for ask in &self.asks {
                parts.push(
                    self.api
                        .pages(ask, rows, out.at(), http, &mut lines)
                        .await?,
                );
            }
            let whole = Whole::of(out.dataset, parts)?;
            return out.answers(&lines, whole).await;
        }
        let asks = self.asks.chunks(ANSWERS_PER_OBJECT).nth(task.0.parse()?);
        let mut failed = Vec::new();
        // The lines up to the last answer the provider did not refuse the files of.
        let mut served = 0;
        for ask in asks.context("there is no such object")? {
            match self.one(ask, http, out).await {
                Ok(line) => {
                    lines.push(line);
                    match self.media.as_ref().map(Media::refused) {
                        Some((FAILURES_PER_OBJECT.., why)) => {
                            // What follows is asked again: its files were not looked for.
                            lines.truncate(served);
                            failed.push(CollectionError::ProviderAcquisitionBlocked(why).into());
                            break;
                        }
                        Some((1.., _)) => {}
                        _ => served = lines.len(),
                    }
                }
                Err(error) => {
                    let stop = foundation_publisher_core::provider_outcome::is_stop(&error);
                    failed.push(error);
                    if stop || failed.len() == FAILURES_PER_OBJECT {
                        break;
                    }
                }
            }
        }
        if !lines.is_empty() {
            out.answers(&lines, Whole::body()).await?;
        }
        if let Some(media) = &self.media {
            println!("onbid files: {}", media.became());
        }
        failed.pop().map_or(Ok(()), Err)
    }
}

fn item_lists(contract: &Contract) -> Vec<Ask> {
    contract
        .combinations()
        .into_iter()
        .map(|(code, flag)| vec![("prptDivCd", code), ("pvctTrgtYn", flag)])
        .collect()
}

/// Every announcement whose 개찰일 is in the window, which opens no later than the last list was read.
fn announcement_lists(
    contract: &Contract,
    answers: &Answers,
    seen: &Seen,
    at: DateTime<Utc>,
) -> anyhow::Result<Vec<Ask>> {
    let window = answers
        .opened
        .context("a list of announcements is asked by 개찰일")?;
    let today = kst_date(at);
    let mut from = today - Duration::days(window.days_before);
    if let Some(last) = seen.last_landed_at() {
        from = from.min(kst_date(last));
    }
    let day = |day: chrono::NaiveDate| day.format("%Y%m%d").to_string();
    Ok(contract
        .property_codes()
        .map(|code| {
            vec![
                ("cltrTypeCd", REAL_ESTATE.to_owned()),
                ("prptDivCd", code.clone()),
                ("opbdDtStart", day(from)),
                ("opbdDtEnd", day(today + Duration::days(window.days_after))),
            ]
        })
        .collect())
}

/// One round, as the item list last told it.
struct Round<'a> {
    item: &'a str,
    condition: i64,
    /// Its last change and its bid's end, while it is listed.
    open: Option<(&'a str, &'a str)>,
    told: DateTime<Utc>,
}

/// The rounds `listed` holds, by item and condition.
fn rounds(listed: &Seen) -> impl Iterator<Item = Round<'_>> {
    listed.items().filter_map(|(name, said, told)| {
        let (item, condition) = name.rsplit_once('/')?;
        let open = match said.strip_prefix(OPEN) {
            Some(dates) => Some(dates.split_once(' ')?),
            None => None,
        };
        Some(Round {
            item,
            condition: condition.parse().ok()?,
            open,
            told,
        })
    })
}

fn ask_of(item: &str, condition: i64) -> Ask {
    vec![
        ("cltrMngNo", item.to_owned()),
        ("pbctCdtnNo", condition.to_string()),
    ]
}

/// The results of the rounds that left the list, the first to leave first; one the provider had none of yet is asked again
/// another day.
fn results_owed(listed: &Seen, seen: &Seen, at: DateTime<Utc>) -> Vec<Ask> {
    let mut owed: Vec<_> = rounds(listed)
        .filter(|round| round.open.is_none())
        .filter(|round| {
            let name = round_name(round.item, round.condition);
            match (seen.get(&name), seen.when(&name)) {
                (Some(said), Some(asked)) if asked >= round.told => {
                    !is_settled(said) && kst_date(asked) < kst_date(at)
                }
                _ => true,
            }
        })
        .collect();
    owed.sort_by_key(|round| (round.told, round.item, round.condition));
    owed.iter()
        .map(|round| ask_of(round.item, round.condition))
        .collect()
}

/// The listed items never answered, answered in part, or changed since: each through its round that ends first of those
/// still open for bids, the first to end first.
fn items_owed(listed: &Seen, seen: &Seen, at: DateTime<Utc>) -> Vec<Ask> {
    let now = kst_digits(at);
    let mut items: BTreeMap<&str, (_, &str)> = BTreeMap::new();
    for round in rounds(listed) {
        let Some((changed, ends)) = round.open else {
            continue;
        };
        let unknown = ends == UNKNOWN;
        let turn = (
            !unknown && ends < now.as_str(),
            unknown,
            ends,
            round.condition,
        );
        let item = items.entry(round.item).or_insert((turn, UNKNOWN));
        item.0 = item.0.min(turn);
        // `-` is less than any digit.
        item.1 = item.1.max(changed);
    }
    let mut owed: Vec<_> = items
        .into_iter()
        .filter(
            |(item, (_, changed))| match (seen.get(item), seen.when(item)) {
                (Some(said), Some(asked)) => {
                    !is_settled(said) || *changed > kst_digits(asked).as_str()
                }
                _ => true,
            },
        )
        .map(|(item, ((ended, unknown, ends, condition), _))| {
            ((ended, unknown, ends, item), condition)
        })
        .collect();
    owed.sort_unstable();
    owed.into_iter()
        .map(|((.., item), condition)| ask_of(item, condition))
        .collect()
}

/// The items that left the list before their answer was whole.
fn closed_items_owed(listed: &Seen, seen: &Seen) -> Vec<Ask> {
    let mut listed_now = BTreeSet::new();
    let mut closed: BTreeMap<&str, i64> = BTreeMap::new();
    for round in rounds(listed) {
        if round.open.is_some() {
            listed_now.insert(round.item);
        } else {
            let condition = closed.entry(round.item).or_insert(round.condition);
            *condition = round.condition.min(*condition);
        }
    }
    closed
        .into_iter()
        .filter(|(item, _)| !listed_now.contains(item))
        .filter(|(item, _)| seen.get(item).is_none_or(|said| !is_settled(said)))
        .map(|(item, condition)| ask_of(item, condition))
        .collect()
}

/// The announcements never answered, answered in part, or whose row changed since.
fn announcements_owed(listed: &Seen, seen: &Seen) -> Vec<Ask> {
    listed
        .items()
        .filter(|(_, said, _)| said.starts_with(ROW))
        .filter(
            |(number, _, told)| match (seen.get(number), seen.when(number)) {
                (Some(said), Some(asked)) => !is_settled(said) || asked < *told,
                _ => true,
            },
        )
        .map(|(number, ..)| vec![("pbancMngNo", number.to_owned())])
        .collect()
}

/// A listed round: its last change and its bid's end follow.
const OPEN: &str = "open ";
/// A round that left the list.
const CLOSED: &str = "closed";
/// An announcement's row: its digest follows.
const ROW: &str = "row ";
const WHOLE: &str = "whole";
/// An answer that was not whole: how many of them in a row follows.
const NOT_WHOLE: &str = "asked ";
/// A date the provider does not give.
const UNKNOWN: &str = "-";

fn round_name(item: &str, condition: i64) -> String {
    format!("{item}/{condition}")
}

fn asks_so_far(said: &str) -> Option<u32> {
    said.strip_prefix(NOT_WHOLE)?.parse().ok()
}

/// Whether what `said` is of is asked again only when the provider changes it: its answer is whole, or was asked for often
/// enough.
fn is_settled(said: &str) -> bool {
    asks_so_far(said).is_none_or(|asks| asks >= ASKS)
}

/// What an answer about `name` says, after what `seen` holds of it.
fn said(seen: &Seen, name: &str, whole: bool) -> String {
    if whole {
        return WHOLE.to_owned();
    }
    let before = seen.get(name).and_then(asks_so_far).unwrap_or(0);
    format!("{NOT_WHOLE}{}", before + 1)
}

/// How the landed files of `answers` are read.
///
/// # Errors
/// There is no such file.
pub fn rule(answers: &Answers) -> anyhow::Result<Rule> {
    let told: Told = match answers.file.as_str() {
        "item-list" => told_rounds,
        "announcement-list" => told_announcements,
        "announcement-bid-result-list" => |_, _| Ok(BTreeMap::new()),
        "item-bid-result" => told_results,
        "item-bid-info" => told_bid_infos,
        "item-detail" => |seen, lines| told_details(seen, lines, "cltrMngNo"),
        "announcement-detail" => |seen, lines| told_details(seen, lines, "pbancMngNo"),
        other => bail!("온비드 has no {other}"),
    };
    Ok(Rule { told, version: 1 })
}

type Lines<'a> = &'a mut dyn Iterator<Item = anyhow::Result<JsonValue>>;

/// The rounds an item list shows for the first time or changed, and those it no longer shows. A list that was cut short
/// (the ones landed before the engine) tells nothing: what it leaves out has not ended.
fn told_rounds(seen: &Seen, lines: Lines<'_>) -> anyhow::Result<BTreeMap<String, String>> {
    let contract = Contract::compiled()?;
    let mut left: BTreeMap<(String, String), Option<u64>> = contract
        .combinations()
        .into_iter()
        .map(|combination| (combination, Some(0)))
        .collect();
    let mut shown = BTreeMap::new();
    for line in lines {
        let line = line?;
        let asked = |name: &str| {
            line["request"][name]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let combination = (asked("prptDivCd"), asked("pvctTrgtYn"));
        match contract.answered(&line) {
            // After rows it is a list that broke off, not one that ended.
            Some(Answer::NoData) => {
                if let Some(end @ Some(0)) = left.get_mut(&combination) {
                    *end = None;
                }
            }
            Some(Answer::Rows { items, total }) => {
                if let Some(Some(read)) = left.get_mut(&combination) {
                    *read += items.len() as u64;
                    if *read >= total {
                        left.insert(combination, None);
                    }
                }
                shown.extend(items.iter().filter_map(open_round));
            }
            Some(Answer::QuotaRefused) | None => {}
        }
    }
    if left.values().any(Option::is_some) {
        return Ok(BTreeMap::new());
    }
    let closed: Vec<_> = seen
        .items()
        .filter(|(name, said, _)| said.starts_with(OPEN) && !shown.contains_key(*name))
        .map(|(name, ..)| (name.to_owned(), CLOSED.to_owned()))
        .collect();
    shown.retain(|name, said| seen.get(name) != Some(said.as_str()));
    shown.extend(closed);
    Ok(shown)
}

/// The name of an item list's row and what it says; none of a row without its two numbers.
fn open_round(row: &JsonValue) -> Option<(String, String)> {
    let item = row["cltrMngNo"].as_str().map(str::trim)?;
    let condition = match &row["pbctCdtnNo"] {
        JsonValue::Number(number) => number.as_i64(),
        JsonValue::String(text) => text.trim().parse().ok(),
        _ => None,
    }?;
    let date = |field: &str| kst_of(&row[field]).unwrap_or_else(|| UNKNOWN.to_owned());
    let said = format!("{OPEN}{} {}", date("mdfcnDt"), date("cltrBidEndDt"));
    (!item.is_empty()).then(|| (round_name(item, condition), said))
}

/// The announcements whose row is new or changed.
fn told_announcements(seen: &Seen, lines: Lines<'_>) -> anyhow::Result<BTreeMap<String, String>> {
    let contract = Contract::compiled()?;
    let mut rows = BTreeMap::new();
    for line in lines {
        let Some(Answer::Rows { items, .. }) = contract.answered(&line?) else {
            continue;
        };
        for row in items {
            if let Some(number) = row["pbancMngNo"].as_str().map(str::trim) {
                if !number.is_empty() {
                    let digest = Sha256::digest(row.to_string().as_bytes());
                    rows.insert(number.to_owned(), format!("{ROW}{digest:x}"));
                }
            }
        }
    }
    rows.retain(|number, said| seen.get(number) != Some(said.as_str()));
    Ok(rows)
}

fn told_results(seen: &Seen, lines: Lines<'_>) -> anyhow::Result<BTreeMap<String, String>> {
    let contract = Contract::compiled()?;
    let mut results = BTreeMap::new();
    for line in lines {
        let line = line?;
        let asked = |name: &str| line["request"][name].as_str();
        let whole = match contract.answered(&line) {
            Some(Answer::Rows { .. }) => true,
            Some(Answer::NoData) => false,
            Some(Answer::QuotaRefused) | None => continue,
        };
        if let (Some(item), Some(condition)) = (asked("cltrMngNo"), asked("pbctCdtnNo")) {
            let name = format!("{item}/{condition}");
            let said = said(seen, &name, whole);
            results.insert(name, said);
        }
    }
    Ok(results)
}

/// The items by the number they were asked with. The list shows them, so one answered with nothing is asked again.
fn told_bid_infos(seen: &Seen, lines: Lines<'_>) -> anyhow::Result<BTreeMap<String, String>> {
    let contract = Contract::compiled()?;
    let mut items = BTreeMap::new();
    for line in lines {
        let line = line?;
        let whole = match contract.answered(&line) {
            Some(Answer::Rows { .. }) => true,
            Some(Answer::NoData) => false,
            Some(Answer::QuotaRefused) | None => continue,
        };
        if let Some(item) = line["request"]["cltrMngNo"].as_str() {
            items.insert(item.to_owned(), said(seen, item, whole));
        }
    }
    Ok(items)
}

/// The details by the number they were asked with, whole once every file they name is stored; and those files. The list
/// shows them, so one answered with nothing is not whole.
fn told_details(
    seen: &Seen,
    lines: Lines<'_>,
    number: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    let contract = Contract::compiled()?;
    let mut details = BTreeMap::new();
    for line in lines {
        let line = line?;
        details.extend(media::told_files(&line));
        let (whole, is_ask) = match contract.answered(&line) {
            Some(Answer::Rows { items, .. }) => {
                let whole = items.iter().all(|item| contract.media.all_stored(item));
                (whole, whole || media::kept_every_kind(&line))
            }
            Some(Answer::NoData) => (false, true),
            Some(Answer::QuotaRefused) | None => continue,
        };
        if let Some(name) = line["request"][number].as_str() {
            let said = if is_ask {
                said(seen, name, whole)
            } else {
                // No ask: what it lacks is what that collector did not store.
                format!("{NOT_WHOLE}0")
            };
            details.insert(name.to_owned(), said);
        }
    }
    Ok(details)
}

/// The 14 digits (`yyyyMMddHHmmss`, Korean time) of a provider's date, which may leave out its seconds.
fn kst_of(value: &JsonValue) -> Option<String> {
    let text = match value {
        JsonValue::String(text) => text.trim().to_owned(),
        JsonValue::Number(number) => number.to_string(),
        _ => return None,
    };
    let digits = text.bytes().all(|byte| byte.is_ascii_digit());
    match text.len() {
        12 if digits => Some(format!("{text}00")),
        14 if digits => Some(text),
        _ => None,
    }
}

/// An instant as [`kst_of`] writes it.
fn kst_digits(at: DateTime<Utc>) -> String {
    (at + Duration::hours(KST_HOURS))
        .format("%Y%m%d%H%M%S")
        .to_string()
}

#[cfg(test)]
mod tests;
