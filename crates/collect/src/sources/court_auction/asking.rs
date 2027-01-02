//! One question to the site until it answers, and the line Bronze keeps of it.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use collection_application::{
    ask, AskRules, AskTally, Asked, CourtAuctionSessions, PaceGate, SiteMethod, SiteRequest,
};
use futures_util::stream::{self, StreamExt as _};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use super::Site;

/// What one run's asking shares: the sessions, one gate per pace group, the rules and the tally.
pub struct Asking<'a> {
    site: &'a Site,
    sessions: &'a dyn CourtAuctionSessions,
    gates: BTreeMap<String, PaceGate>,
    rules: AskRules,
    pub tally: AskTally,
    /// By a screen's path, the questions put to it and how many of them it answered.
    screens: Mutex<BTreeMap<String, (usize, usize)>>,
    now: fn() -> DateTime<Utc>,
}

/// What one screen asks.
pub struct Question<'a> {
    pub operation: &'a str,
    pub path: &'a str,
    /// What this screen sends besides every screen's headers.
    pub headers: &'a BTreeMap<String, String>,
    pub pace_group: &'a str,
    pub body: JsonValue,
    /// What the list said of a property or case then.
    pub print: Option<&'a str>,
}

/// One question the site answered, or failed past its retries.
pub struct Answer {
    /// Its line, without how the read ended and the body.
    pub line: JsonValue,
    /// The payload (`data`) and the body it came in, or why there is none and what came instead.
    pub read: Result<(JsonValue, String), (String, Option<String>)>,
}

impl Answer {
    /// The payload; null when there is none.
    #[must_use]
    pub fn data(&self) -> &JsonValue {
        self.read
            .as_ref()
            .map_or(&JsonValue::Null, |(data, _)| data)
    }

    /// The rows the answer lists at `pointer`, none when it lists none.
    #[must_use]
    pub fn rows(&self, pointer: &str) -> &[JsonValue] {
        at(self.data(), pointer)
            .and_then(JsonValue::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// The line Bronze keeps.
    #[must_use]
    pub fn into_line(self) -> String {
        let Self { mut line, read } = self;
        match read {
            Ok((_, body)) => {
                line["read_outcome"] = json!("read");
                line["body"] = json!(body);
            }
            Err((why, body)) => {
                line["read_outcome"] = json!("failed");
                line["failure"] = json!(why);
                line["body"] = json!(body);
            }
        }
        line.to_string()
    }
}

/// What a payload holds at `pointer`, which names it as the whole answer's `/data`.
#[must_use]
pub fn at<'a>(data: &'a JsonValue, pointer: &str) -> Option<&'a JsonValue> {
    data.pointer(pointer.strip_prefix("/data")?)
}

impl<'a> Asking<'a> {
    /// # Errors
    /// A pace group's bounds are not valid.
    pub fn new(
        site: &'a Site,
        sessions: &'a dyn CourtAuctionSessions,
        now: fn() -> DateTime<Utc>,
    ) -> anyhow::Result<Self> {
        let session = &site.session;
        let gate = |(group, rule): (&String, _)| {
            let gate = PaceGate::new(group, rule).map_err(anyhow::Error::msg)?;
            Ok((group.clone(), gate))
        };
        Ok(Self {
            site,
            sessions,
            gates: site.pace.iter().map(gate).collect::<anyhow::Result<_>>()?,
            rules: AskRules {
                signals: site.block_signals.clone(),
                block_waits: session
                    .block_waits_seconds
                    .iter()
                    .copied()
                    .map(Duration::from_secs)
                    .collect(),
                failure_retries: session.failure_retries,
                failure_wait: Duration::from_secs(session.failure_wait_seconds),
            },
            tally: AskTally::default(),
            screens: Mutex::default(),
            now,
        })
    }

    fn told(&self, path: &str, tell: impl FnOnce(&mut (usize, usize))) {
        let mut screens = self.screens.lock().unwrap_or_else(PoisonError::into_inner);
        tell(screens.entry(path.to_owned()).or_default());
    }

    /// An answer of the screen at `path` holds nothing, so it is none.
    pub fn said_nothing(&self, path: &str) {
        self.told(path, |(_, answered)| *answered = answered.saturating_sub(1));
    }

    /// The paths of the screens that answered none of their questions, and how many those were.
    #[must_use]
    pub fn unanswered(&self) -> Vec<(String, usize)> {
        let screens = self.screens.lock().unwrap_or_else(PoisonError::into_inner);
        let none = screens.iter().filter(|(_, (_, answered))| *answered == 0);
        none.map(|(path, (asked, _))| (path.clone(), *asked))
            .collect()
    }

    /// Whether `status` is one the site blocks with.
    #[must_use]
    pub fn blocks_with(&self, status: u16) -> bool {
        self.rules.signals.http_statuses.contains(&status)
    }

    /// The most a pace group ever has in flight.
    #[must_use]
    pub fn at_once(&self, pace_group: &str) -> usize {
        self.site
            .pace
            .get(pace_group)
            .map_or(1, |rule| rule.max.max(1) as usize)
    }

    /// As of now.
    #[must_use]
    pub fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }

    /// Asks one question; none when `until` came first.
    ///
    /// # Errors
    /// `source.yaml` has no such pace group.
    pub async fn ask(
        &self,
        question: Question<'_>,
        until: Instant,
    ) -> anyhow::Result<Option<Answer>> {
        let gate = self
            .gates
            .get(question.pace_group)
            .with_context(|| format!("source.yaml has no pace {:?}", question.pace_group))?;
        let mut line = json!({
            "operation": question.operation,
            "request": question.body,
            "requested_at_utc": self.now().to_rfc3339(),
        });
        if let Some(print) = question.print {
            line["list_fingerprint"] = json!(print);
        }
        let request = SiteRequest {
            method: SiteMethod::Post,
            path: question.path.to_owned(),
            headers: self
                .site
                .session
                .headers
                .iter()
                .chain(question.headers)
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            body: Some(question.body),
        };
        let asked = ask(
            self.sessions,
            gate,
            &self.rules,
            &self.tally,
            &request,
            until,
        )
        .await;
        self.told(question.path, |(put, answered)| {
            *put += 1;
            *answered += usize::from(matches!(asked, Asked::Data { .. }));
        });
        let (status, read) = match asked {
            Asked::Unfinished => return Ok(None),
            Asked::Data { data, reply } => (Some(reply.status), Ok((data, reply.body))),
            Asked::Failed { reason, reply } => (
                reply.as_ref().map(|reply| reply.status),
                Err((reason, reply.map(|reply| reply.body))),
            ),
        };
        line["http_status"] = json!(status);
        Ok(Some(Answer { line, read }))
    }

    /// Asks every question, `at_once` at a time, and returns the answers in the order asked; none of one `until` cut off.
    ///
    /// # Errors
    /// As [`Self::ask`].
    pub async fn all(
        &self,
        questions: Vec<Question<'_>>,
        at_once: usize,
        until: Instant,
    ) -> anyhow::Result<Vec<Option<Answer>>> {
        // Built here, run only as the stream polls them: a closure held by the stream is not general enough to be sent.
        let asks: Vec<_> = questions
            .into_iter()
            .map(|question| self.ask(question, until))
            .collect();
        let mut answers = stream::iter(asks).buffered(at_once.max(1));
        let mut all = Vec::new();
        while let Some(answer) = answers.next().await {
            all.push(answer?);
        }
        Ok(all)
    }
}

/// The body of a screen's request: `fields` in one object the screen names.
#[must_use]
pub fn body(object: &str, fields: impl IntoIterator<Item = (String, JsonValue)>) -> JsonValue {
    json!({ object: fields.into_iter().collect::<serde_json::Map<_, _>>() })
}

/// The fields of a listed row a screen sends back, as it lists them.
pub fn sent_back<'a>(
    row: &'a JsonValue,
    fields: &'a [String],
) -> impl Iterator<Item = (String, JsonValue)> + 'a {
    fields
        .iter()
        .map(|field| (field.clone(), row[field.as_str()].clone()))
}

/// What a screen always sends.
pub fn constant(
    fields: &BTreeMap<String, String>,
) -> impl Iterator<Item = (String, JsonValue)> + '_ {
    fields
        .iter()
        .map(|(field, value)| (field.clone(), json!(value)))
}
