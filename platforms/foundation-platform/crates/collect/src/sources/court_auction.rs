//! 법원경매정보 (courtauction.go.kr), asked as the site's own screens ask it.
//!
//! One run asks the lists, the 공통코드, the 매각공고 and the 배당요구종기공고 whole, then what is due of the case documents, the
//! 물건상세 and the 매각물건명세서, on one pool of sessions and until one deadline ([`asking`]). What is due is told from the
//! lines Bronze holds ([`told`]). A case is due by the site's list; one that left the list is asked until the results of its
//! last sales came, and until it is closed. Its 사건상세 says of each property what changes with a sale, so a 물건상세, which
//! brings its photos every time, is asked when the property is new or its case names new papers of it ([`due`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use anyhow::{ensure, Context as _};
use chrono::{DateTime, Utc};
use collection_application::CourtAuctionSessions;
use collection_domain::{
    court_auction::{BlockSignals, PaceRule, RecrawlRule},
    CollectionError,
};
use foundation_publisher_core::provider_outcome::Unanswered;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use crate::{
    bronze::Bronze,
    data_go_kr::kst_date,
    run::Failed,
    seen::Rule,
    spec::{Dataset, Mode, Spec},
};

pub mod asking;
mod cases;
mod details;
mod due;
mod lists;
mod notices;
mod photos;
mod specifications;
mod told;

use asking::Asking;

/// This source's description.
pub const SOURCE: &str =
    include_str!("../../../../datasets/sources/courtauction-go-kr/source.yaml");

/// The names of the answers, which the Silver load reads too.
const CONTRACT: &str = include_str!(
    "../../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"
);

/// How the site is asked: the `site` of its `source.yaml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub session: Session,
    pub block_signals: BlockSignals,
    /// The endpoint groups' requests in flight.
    pub pace: BTreeMap<String, PaceRule>,
    pub budget_seconds: Budgets,
    /// When a listed property or case is due again.
    pub recrawl: RecrawlRule,
    /// The fields of a listed property whose change makes it due.
    pub changed_by: Vec<String>,
    /// How many days after its sale a property that left the list is asked every day.
    pub result_within_days: i64,
    /// What the site calls a case that is not closed.
    pub open_case_code: String,
}

/// How sessions are opened, renewed and given time.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub browser_profile: String,
    pub pool_size: usize,
    pub opening_path: String,
    pub request_timeout_seconds: u64,
    pub block_waits_seconds: Vec<u64>,
    pub failure_retries: u32,
    pub failure_wait_seconds: u64,
    /// What the site's screens send with every request.
    pub headers: BTreeMap<String, String>,
}

/// How long the run asks, and what of it is kept for a step.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    pub run: u64,
    pub notices: u64,
    pub dividends: u64,
    pub cases: u64,
    pub details: u64,
    pub specifications: u64,
}

/// The source: its `source.yaml` and what it shares with the Silver load, each dataset's two halves as one.
#[derive(Clone, Debug, Deserialize)]
pub struct Court {
    #[serde(skip)]
    site: Option<Site>,
    item_search: lists::Search,
    sale_result_search: lists::Search,
    item_detail: details::ItemDetail,
    common_codes: notices::CommonCodes,
    case_documents: cases::CaseDocuments,
    sale_notices: notices::SaleNotices,
    dividend_notices: notices::DividendNotices,
    sale_specifications: specifications::SaleSpecifications,
}

impl Court {
    /// The source `spec` describes.
    ///
    /// # Errors
    /// `source.yaml` or the contract lacks a field, or both state it.
    pub fn of(spec: &Spec) -> anyhow::Result<Self> {
        let mut contract: JsonValue =
            serde_json::from_str(CONTRACT).context("courtauction-go-kr.contract.json")?;
        let sections = contract
            .as_object_mut()
            .context("the contract is an object")?;
        for section in sections.values_mut() {
            if let Some(documents) = section.get_mut("documents").and_then(|v| v.as_array_mut()) {
                for document in documents {
                    asked_by(spec, document)?;
                }
            }
            asked_by(spec, section)?;
        }
        let mut court: Self = serde_json::from_value(contract)
            .context("source.yaml and courtauction-go-kr.contract.json")?;
        court.site = Some(spec.site.clone().context("source.yaml states no site")?);
        Ok(court)
    }

    /// The source as compiled in.
    ///
    /// # Errors
    /// As [`Self::of`].
    fn compiled() -> anyhow::Result<Self> {
        Self::of(&Spec::of(SOURCE)?)
    }

    fn site(&self) -> anyhow::Result<&Site> {
        self.site.as_ref().context("source.yaml states no site")
    }
}

/// Adds what `source.yaml` says of a contract section's dataset to it.
fn asked_by(spec: &Spec, section: &mut JsonValue) -> anyhow::Result<()> {
    let slug = section["dataset_slug"].as_str().unwrap_or_default();
    let Some(Mode::Screens(asked)) = spec.datasets.get(slug).map(|dataset| &dataset.mode) else {
        return Ok(());
    };
    let slug = slug.to_owned();
    for (field, value) in asked {
        ensure!(
            section.get(field).is_none(),
            "source.yaml and the contract both state {slug}.{field}"
        );
        section[field.as_str()] = value.clone();
    }
    Ok(())
}

/// How the landed lines of `dataset` are read back; none of a dataset asked whole every run.
#[must_use]
pub fn rule(dataset: &Dataset) -> Option<Rule> {
    match dataset.slug.as_str() {
        "case_detail" => Some(Rule {
            told: told::cases,
            version: 2,
        }),
        "item_detail" => Some(Rule {
            told: told::details,
            version: 2,
        }),
        "dividend_notice" => Some(Rule::first(told::dividends)),
        "sale_result" => Some(Rule::first(told::sale_results)),
        "sale_specification" => Some(Rule::first(told::specifications)),
        _ => None,
    }
}

/// The datasets of a run, by name.
#[derive(Default)]
pub struct Outs<'a> {
    pub all: BTreeMap<String, Bronze<'a>>,
    /// Those of which it is not known what they gave: they only land, for nothing is asked blind.
    pub unknown: BTreeSet<String>,
}

impl<'a> Outs<'a> {
    fn lands(&mut self, slug: &str) -> anyhow::Result<&mut Bronze<'a>> {
        self.all
            .get_mut(slug)
            .with_context(|| format!("the lane does not name {slug}"))
    }

    /// The dataset, when it is known what it gave.
    fn known(&self, slug: &str) -> Option<&Bronze<'a>> {
        self.all.get(slug).filter(|_| !self.unknown.contains(slug))
    }

    fn known_mut(&mut self, slug: &str) -> Option<&mut Bronze<'a>> {
        self.all
            .get_mut(slug)
            .filter(|_| !self.unknown.contains(slug))
    }
}

/// What a run did, for its log.
#[derive(Debug, Default, Serialize)]
struct Report {
    #[serde(flatten)]
    steps: BTreeMap<&'static str, JsonValue>,
}

/// Collects one run into `outs` and returns what failed. What was read lands also when a later step fails.
pub async fn collect(
    spec: &Spec,
    sessions: &dyn CourtAuctionSessions,
    outs: &mut Outs<'_>,
    at: DateTime<Utc>,
    now: fn() -> DateTime<Utc>,
) -> Failed {
    let mut failed = Failed::new();
    let mut report = Report::default();
    if let Err(error) = steps(spec, sessions, outs, at, now, &mut report, &mut failed).await {
        failed.push(("collect".to_owned(), error));
    }
    println!("courtauction.go.kr: {}", json!(report));
    failed
}

async fn steps(
    spec: &Spec,
    sessions: &dyn CourtAuctionSessions,
    outs: &mut Outs<'_>,
    at: DateTime<Utc>,
    now: fn() -> DateTime<Utc>,
    report: &mut Report,
    failed: &mut Failed,
) -> anyhow::Result<()> {
    let court = Court::of(spec)?;
    let site = court.site()?;
    let asking = Asking::new(site, sessions, now)?;
    let budgets = site.budget_seconds;
    let seconds = Duration::from_secs;
    let end = Instant::now() + seconds(budgets.run);
    let today = kst_date(at);

    // The lists land as soon as they are read: a run killed later keeps them.
    let mut items = lists::read(&court.item_search, &asking, today, end).await?;
    // Tens of thousands are in progress on any day: none is no list, and the Silver load would read one that ended them all.
    let nothing_listed = items.whole && items.rows == 0;
    if nothing_listed {
        items = lists::List::default();
    }
    let results = lists::read(&court.sale_result_search, &asking, today, end).await?;
    for (role, search, list) in [
        ("item_search", &court.item_search, &items),
        ("sale_result_search", &court.sale_result_search, &results),
    ] {
        report.steps.insert(role, json!(list));
        outs.lands(&search.dataset_slug)?
            .screen(&search.operation, &list.lines)
            .await?;
        if !list.whole {
            failed.push(unanswered(role, "the list was not read to its end"));
        }
    }

    let codes = notices::codes(&court.common_codes, &asking, end).await?;
    outs.lands(&court.common_codes.dataset_slug)?
        .screen(&court.common_codes.operation, &codes.lines)
        .await?;
    if let Some(why) = codes.failure {
        failed.push(unanswered("common_codes", &why));
    }

    let until = (Instant::now() + seconds(budgets.notices)).min(end);
    let sale_notices = notices::sale_notices(&court.sale_notices, &asking, today, until).await?;
    report.steps.insert("sale_notices", json!(sale_notices));
    outs.lands(&court.sale_notices.dataset_slug)?
        .screen(&court.sale_notices.operation, &sale_notices.lines)
        .await?;

    let until = (Instant::now() + seconds(budgets.dividends)).min(end);
    let dividends = notices::dividend_notices(
        &court.dividend_notices,
        &asking,
        &sale_notices.courts,
        outs.known(&court.dividend_notices.dataset_slug)
            .map(|out| &out.seen),
        until,
    )
    .await?;
    report.steps.insert("dividend_notices", json!(dividends));
    outs.lands(&court.dividend_notices.dataset_slug)?
        .screen(&court.dividend_notices.operation, &dividends.lines)
        .await?;

    let listed = due::listed(&items.lines, &court.item_detail, &site.changed_by);
    let mut left = due::Left::of(
        &court,
        site,
        outs,
        &listed,
        items.whole,
        &results.lines,
        today,
    )?;
    drop((items, results));

    let documents = &court.case_documents;
    let case_detail = &documents.case_detail()?.dataset_slug;
    let mut offered = Vec::new();
    if let Some(details) = outs.known(case_detail) {
        let asked = due::cases(due::cases_of(&listed), &details.seen, &site.recrawl, today);
        let whole: BTreeSet<_> = asked.iter().map(|case| case.key.as_str()).collect();
        left.cases.retain(|case| !whole.contains(case.key.as_str()));
        let until = (Instant::now() + seconds(budgets.cases)).min(end);
        let mut into = Vec::new();
        for document in &documents.documents {
            let out = outs.lands(&document.dataset_slug)?;
            into.push(out.parts(&document.operation)?);
        }
        // What the cases say decides what is asked of their properties.
        let seen = &mut outs.lands(case_detail)?.seen;
        let mut said = |line: &str| {
            let line = serde_json::from_str(line)?;
            for property in told::properties_of(&line) {
                offered.extend(specifications::offered(
                    &court.sale_specifications,
                    &property,
                ));
            }
            seen.hear(&mut std::iter::once(Ok(line)), told::cases, at)?;
            Ok(())
        };
        let left_cases = &left.cases;
        let read = cases::read(
            documents, &asking, &asked, left_cases, &mut into, &mut said, until,
        )
        .await;
        for (document, lines) in documents.documents.iter().zip(into) {
            let out = outs.lands(&document.dataset_slug)?;
            out.came(&lines.finish().await?);
        }
        report.steps.insert("case_documents", json!(read?));
        let results = left.results(&outs.lands(case_detail)?.seen, at);
        report.steps.insert("results_waited_for", json!(results));
    }

    let asked = outs.known(&court.item_detail.dataset_slug).map(|details| {
        let cases = outs.known(case_detail).map(|cases| &cases.seen);
        due::details(listed, &details.seen, cases, today)
    });
    if let (Some(asked), Some(out)) = (asked, outs.known_mut(&court.item_detail.dataset_slug)) {
        let until =
            (Instant::now() + seconds(budgets.details)).min(end - seconds(budgets.specifications));
        let read = details::read(&court, &asking, &asked, out, until).await?;
        report.steps.insert("item_detail", json!(read));
    }

    if let Some(out) = outs.known_mut(&court.sale_specifications.dataset_slug) {
        let wanted = specifications::owed(offered, &out.seen, today);
        let specs = &court.sale_specifications;
        let read = specifications::read(spec, specs, &asking, &wanted, out, end).await?;
        report.steps.insert("sale_specifications", json!(read));
        if read.refused {
            let why = "courtauction.go.kr: the document viewer refused the run".to_owned();
            failed.push((
                "sale_specifications".to_owned(),
                CollectionError::ProviderAcquisitionBlocked(why).into(),
            ));
        }
    }

    let counts = asking.tally.counts();
    report.steps.insert("asking", json!(counts));
    report.steps.insert("sessions", json!(sessions.sessions()));
    for (path, asked) in asking.unanswered() {
        let why = format!("none of its {asked} questions was answered");
        failed.push(unanswered(&path, &why));
    }
    ensure!(
        counts.answered > 0,
        "the site answered nothing in this run ({} requests, {} blocks, {} renewals)",
        counts.requests,
        counts.blocks,
        counts.renewals
    );
    ensure!(
        !nothing_listed,
        "the whole country held no property in progress, so it is no list; the rest of the run landed"
    );
    Ok(())
}

/// What the site did not answer whole. What was read lands, and the next run asks again.
fn unanswered(what: &str, why: &str) -> (String, anyhow::Error) {
    (
        what.to_owned(),
        Unanswered(format!("courtauction.go.kr: {why}")).into(),
    )
}

/// The sessions of `spec`, opened at `base_url` (its own, or a test's server).
///
/// # Errors
/// The profile is not one the client knows.
#[cfg(unix)]
pub fn sessions(
    spec: &Spec,
    base_url: &str,
) -> anyhow::Result<collection_infrastructure::BrowserSessionPool> {
    let session = &spec
        .site
        .as_ref()
        .context("source.yaml states no site")?
        .session;
    collection_infrastructure::BrowserSessionPool::new(
        collection_infrastructure::BrowserSessionConfig {
            base_url: base_url.to_owned(),
            browser_profile: session.browser_profile.clone(),
            pool_size: session.pool_size,
            opening_path: session.opening_path.clone(),
            request_timeout: Duration::from_secs(session.request_timeout_seconds),
        },
    )
    .map_err(|error| anyhow::anyhow!("the sessions of courtauction.go.kr: {error}"))
}

/// The parts of a property's or a case's name in what was seen.
const PARTS: char = '|';

/// The text of a field; none when it is empty.
fn text(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        JsonValue::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
