//! Accounts Zitadel locked after too many wrong passwords or codes, and the one way back in.
//!
//! Zitadel never unlocks by itself, not even when the person sets a new password with a mailed code. This does, and for
//! that alone: a code from their own mail says who they are, an administrator's change does not. The login page takes no
//! new password for a locked person without that code, so the change its client made is the proof.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{bail, Context};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::zitadel::Api;

/// How often new events are looked for while no one was locked of late.
const LOOK_EVERY: Duration = Duration::from_secs(10);
/// And for an hour after a lock: the login page signs the person in two seconds after their new password.
const LOOK_EVERY_AFTER_A_LOCK: Duration = Duration::from_secs(1);
const AFTER_A_LOCK: Duration = Duration::from_hours(1);
/// How far back the first look goes: longer than a deploy of this service.
const FIRST_LOOK: TimeDelta = TimeDelta::hours(1);
/// How far looks overlap: an event becomes readable a moment after its own time.
const OVERLAP: TimeDelta = TimeDelta::seconds(30);
/// How long looks may fail before the log says so as an error: longer than a deploy of Zitadel.
const MAY_FAIL: Duration = Duration::from_mins(5);
/// The most events Zitadel gives at once.
const PAGE: usize = 1000;
const LOCKED: &str = "user.locked";
const UNLOCKED: &str = "user.unlocked";
const REMOVED: &str = "user.removed";
/// The role of a client that checks passwords for a login page.
const LOGIN_CLIENT: &str = "IAM_LOGIN_CLIENT";
const PASSWORD_CHANGED: &str = "user.human.password.changed";
/// What a one-time code of any kind is told of by: an authenticator app's, a text's, a mail's.
const CODES: [&str; 3] = [
    "user.human.mfa.otp.",
    "user.human.mfa.otp.sms.",
    "user.human.mfa.otp.email.",
];
const WRONG_CODE: &str = "check.failed";
/// How a code is told of: a wrong one, and what ends a run of them (a right one, or no such factor any more).
const TOLD: [&str; 3] = [WRONG_CODE, "check.succeeded", "removed"];

/// One event of an account, as far as an unlock reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The account.
    pub user: String,
    /// Its place among the account's events.
    pub sequence: String,
    /// Its type (`user.locked`).
    pub kind: String,
    /// The user whose request made it.
    pub by: String,
    /// When it was made.
    pub at: DateTime<Utc>,
}

/// Zitadel's accounts, as the login client reaches them.
#[async_trait]
pub trait Accounts: Send + Sync {
    /// Every account's locks and password changes after `since`, oldest first.
    async fn since(&self, since: DateTime<Utc>) -> anyhow::Result<Vec<Event>>;
    /// What `user`'s state and password went through, newest first.
    async fn of(&self, user: &str) -> anyhow::Result<Vec<Event>>;
    /// Whether the last one-time code `user` was asked for was a wrong one.
    async fn guessed_at(&self, user: &str) -> anyhow::Result<bool>;
    /// The clients that check passwords and mailed codes: the staff login page's and the members'.
    async fn login_clients(&self) -> anyhow::Result<BTreeSet<String>>;
    /// Unlocks `user`.
    async fn unlock(&self, user: &str) -> anyhow::Result<()>;
}

/// How far the events were read.
pub struct Read {
    since: DateTime<Utc>,
    seen: BTreeSet<(String, String)>,
}

impl Default for Read {
    fn default() -> Self {
        Self {
            since: Utc::now() - FIRST_LOOK,
            seen: BTreeSet::new(),
        }
    }
}

/// Whether an account with `events` (newest first) is locked and its person has proved who they are since.
///
/// The proof: one of the login pages' `clients` made the lock, and one of them changed their password after it. Not the
/// same one always: whoever knows a colleague's name can lock them on the members' page, and they reset it on the staff's.
#[must_use]
pub fn proved(events: &[Event], clients: &BTreeSet<String>) -> bool {
    let state = |event: &Event| [LOCKED, UNLOCKED, REMOVED].contains(&event.kind.as_str());
    events.iter().position(state).is_some_and(|at| {
        events[at].kind == LOCKED
            && clients.contains(&events[at].by)
            && events[..at]
                .iter()
                .any(|event| event.kind == PASSWORD_CHANGED && clients.contains(&event.by))
    })
}

/// Unlocks who proved themselves since the last look, and says of each new lock whose it is; whether there was one.
///
/// # Errors
/// Zitadel could not be asked; every account was still tried, and the next look tries the failed ones again.
pub async fn look(accounts: &dyn Accounts, read: &mut Read) -> anyhow::Result<bool> {
    let now = Utc::now();
    let events = accounts.since(read.since).await?;
    let next = match events.last() {
        Some(last) if events.len() >= PAGE => last.at,
        _ => now - OVERLAP,
    };
    let (mut seen, mut locked, mut failed) = (BTreeSet::new(), false, None);
    for Event {
        user,
        sequence,
        kind,
        ..
    } in events
    {
        let key = (user, sequence);
        if !read.seen.contains(&key) {
            let user = &key.0;
            if kind == LOCKED {
                locked = true;
                tracing::warn!(%user, "an account is locked");
            } else if let Err(error) = open(accounts, user).await {
                failed = Some(error);
                continue;
            }
        }
        seen.insert(key);
    }
    read.seen = seen;
    if let Some(error) = failed {
        return Err(error);
    }
    read.since = next;
    Ok(locked)
}

/// An unlock forgets the wrong codes too, so a mailbox and a few wrong passwords would buy new guesses at the second
/// factor without end: whoever has wrong codes open is left to an administrator (contract `identity.recoveries`).
async fn open(accounts: &dyn Accounts, user: &str) -> anyhow::Result<()> {
    if !proved(&accounts.of(user).await?, &accounts.login_clients().await?) {
        return Ok(());
    }
    if accounts.guessed_at(user).await? {
        tracing::warn!(%user, "a locked account stays locked: its last one-time code was wrong");
        return Ok(());
    }
    accounts.unlock(user).await?;
    tracing::info!(%user, "an account is unlocked by its mailed code");
    Ok(())
}

/// Looks while the service runs.
pub async fn keep_looking(accounts: impl Accounts) {
    let mut read = Read::default();
    let (mut quick_until, mut failing_since) = (Instant::now(), None);
    loop {
        match look(&accounts, &mut read).await {
            Ok(locked) => {
                failing_since = None;
                if locked {
                    quick_until = Instant::now() + AFTER_A_LOCK;
                }
            }
            Err(error) => {
                let error = format!("{error:#}");
                if failing_since.get_or_insert_with(Instant::now).elapsed() < MAY_FAIL {
                    tracing::warn!(error, "a look for locked accounts failed");
                } else {
                    failing_since = None;
                    tracing::error!(error, "locked accounts are not looked after");
                }
            }
        }
        let quick = Instant::now() < quick_until;
        tokio::time::sleep(if quick {
            LOOK_EVERY_AFTER_A_LOCK
        } else {
            LOOK_EVERY
        })
        .await;
    }
}

/// Zitadel over HTTP.
pub struct ZitadelAccounts {
    api: Api,
}

impl ZitadelAccounts {
    /// Zitadel through `api` (the login client's token, which may read events too).
    #[must_use]
    pub const fn new(api: Api) -> Self {
        Self { api }
    }

    async fn events(&self, query: &Value) -> anyhow::Result<Vec<Event>> {
        self.post("/admin/v1/events/_search", query).await?["events"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|event| {
                let text = |at: &str| event.pointer(at).and_then(Value::as_str).map(str::to_owned);
                Some(Event {
                    user: text("/aggregate/id")?,
                    sequence: text("/sequence")?,
                    kind: text("/type/type")?,
                    by: text("/editor/userId")?,
                    at: text("/creationDate")?.parse().ok()?,
                })
            })
            .collect::<Option<_>>()
            .context("Zitadel answers an event in another shape")
    }

    async fn post(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        let answer = self
            .api
            .request(reqwest::Method::POST, path)
            .json(body)
            .send()
            .await
            .with_context(|| format!("Zitadel did not answer {path}"))?;
        let status = answer.status();
        if !status.is_success() {
            bail!("Zitadel refused {path}: HTTP {status}");
        }
        answer
            .json()
            .await
            .with_context(|| format!("Zitadel's answer to {path} is not JSON"))
    }
}

#[async_trait]
impl Accounts for ZitadelAccounts {
    async fn since(&self, since: DateTime<Utc>) -> anyhow::Result<Vec<Event>> {
        self.events(&json!({
            "asc": true, "limit": PAGE, "aggregateTypes": ["user"], "eventTypes": [LOCKED, PASSWORD_CHANGED],
            "range": { "since": since.to_rfc3339_opts(SecondsFormat::Micros, true) },
        }))
        .await
    }

    async fn of(&self, user: &str) -> anyhow::Result<Vec<Event>> {
        self.events(&json!({
            "asc": false, "limit": 20, "aggregateTypes": ["user"], "aggregateId": user,
            "eventTypes": [LOCKED, UNLOCKED, REMOVED, PASSWORD_CHANGED],
        }))
        .await
    }

    async fn guessed_at(&self, user: &str) -> anyhow::Result<bool> {
        let kinds: Vec<String> = CODES
            .iter()
            .flat_map(|code| TOLD.map(|end| format!("{code}{end}")))
            .collect();
        let last = self
            .events(&json!({
                "asc": false, "limit": 1, "aggregateTypes": ["user"], "aggregateId": user, "eventTypes": kinds,
            }))
            .await?;
        Ok(last
            .first()
            .is_some_and(|event| event.kind.ends_with(WRONG_CODE)))
    }

    async fn login_clients(&self) -> anyhow::Result<BTreeSet<String>> {
        let members = self
            .post(
                "/admin/v1/members/_search",
                &json!({ "query": { "limit": PAGE } }),
            )
            .await?;
        let checks = |member: &&Value| {
            let roles = member["roles"].as_array();
            roles.is_some_and(|roles| roles.iter().any(|role| role == LOGIN_CLIENT))
        };
        let clients: BTreeSet<String> = members["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(checks)
            .filter_map(|member| member["userId"].as_str().map(str::to_owned))
            .collect();
        if clients.is_empty() {
            bail!("Zitadel names no login client, though this service is one");
        }
        Ok(clients)
    }

    async fn unlock(&self, user: &str) -> anyhow::Result<()> {
        self.post(&format!("/v2/users/{user}/unlock"), &json!({}))
            .await
            .map(drop)
    }
}
