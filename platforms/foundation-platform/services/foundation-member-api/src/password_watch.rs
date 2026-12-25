//! Every day, whether each member's new password was set here.
//!
//! A member's password is set at one place (`account.rs`), which audits it. The keys this service holds could set
//! anybody's, so one that was set and has no audit row beside it is told as an ERROR, which the log's alarm watches.
//! An old member's password came with the user (`import_logins.rs`) and a hash made anew at a sign-in is another line of
//! the history: neither is a password set.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{ensure, Context as _};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::zitadel::Api;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon after the start the first look is, and how soon one that failed is made again.
const SOON: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// The looks that fail in a row before that is told: the login server is away for minutes when it is deployed.
const FAILURES: u32 = 3;
/// How far back a look goes: over the last one, so that a restart leaves no gap.
const BACK: TimeDelta = TimeDelta::days(2);
/// How far a password and its audit row may be apart.
const APART: TimeDelta = TimeDelta::minutes(2);
const PAGE: usize = 1000;
const PASSWORD_SET: &str = "user.human.password.changed";

/// The look at the members' passwords, as the members' organization's user manager reads them.
pub struct PasswordWatch {
    api: Api,
    organization: String,
    pool: PgPool,
}

impl PasswordWatch {
    /// The look at the passwords of `organization`'s users through `api`, against the audit rows of `pool`.
    #[must_use]
    pub const fn new(api: Api, organization: String, pool: PgPool) -> Self {
        Self {
            api,
            organization,
            pool,
        }
    }

    /// Looks every day for as long as the service runs.
    pub async fn run(self) {
        let (mut wait, mut failed) = (SOON, 0);
        loop {
            tokio::time::sleep(wait).await;
            match self.look(Utc::now()).await {
                Ok((changed, strange)) => {
                    tracing::info!(
                        changed,
                        strange = strange.len(),
                        "members' passwords held against the audit"
                    );
                    (wait, failed) = (DAY, 0);
                }
                Err(error) => {
                    failed += 1;
                    let error = format!("{error:#}");
                    if failed % FAILURES == 0 {
                        tracing::error!(
                            error,
                            "members' passwords were not held against the audit"
                        );
                    } else {
                        tracing::warn!(error, "members' passwords are looked at again");
                    }
                    wait = AGAIN;
                }
            }
        }
    }

    /// The users whose password changed in the days before `now`, counted, and those of them it was set for elsewhere.
    ///
    /// # Errors
    /// Zitadel or the store could not be asked, or answered what this does not read.
    pub async fn look(&self, now: DateTime<Utc>) -> anyhow::Result<(usize, BTreeSet<String>)> {
        // A password of this minute may have its audit row still to come: the next look sees it.
        let (since, until) = (now - BACK, now - APART);
        let changed = self.changed(since).await?;
        if changed.is_empty() {
            return Ok((0, BTreeSet::new()));
        }
        let mut told: BTreeMap<String, Vec<DateTime<Utc>>> = BTreeMap::new();
        let rows: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT m.zitadel_sub, e.occurred_at FROM member.audit_event e \
             JOIN member.member m ON m.member_id::text = e.object_id \
             WHERE e.action = 'member.sign_in_set' AND e.after->'attributes' @> '\"password\"' \
               AND e.occurred_at >= $1",
        )
        .bind(since - APART)
        .fetch_all(&self.pool)
        .await?;
        for (user, at) in rows {
            told.entry(user).or_default().push(at);
        }
        let mut strange = BTreeSet::new();
        for user in &changed {
            let told = told.get(user).map_or(&[][..], Vec::as_slice);
            for (at, by) in self.set(user, since).await? {
                let here = told.iter().any(|told| (at - told).abs() <= APART);
                if (since..until).contains(&at) && !here {
                    tracing::error!(%user, %at, %by, "a member's password was set past the member service");
                    strange.insert(user.clone());
                }
            }
        }
        Ok((changed.len(), strange))
    }

    /// The users whose password changed since `since`.
    async fn changed(&self, since: DateTime<Utc>) -> anyhow::Result<Vec<String>> {
        let (mut changed, mut read) = (Vec::new(), 0);
        for page in 0.. {
            let body = json!({
                "query": { "offset": (page * PAGE).to_string(), "limit": PAGE, "asc": true },
                "sortingColumn": "USER_FIELD_NAME_CREATION_DATE",
                "queries": [
                    { "organizationIdQuery": { "organizationId": self.organization } },
                    { "typeQuery": { "type": "TYPE_HUMAN" } },
                ],
            });
            let answer = self.asked("/v2/users", &body).await?;
            let users = answer["result"].as_array().map_or(&[][..], Vec::as_slice);
            for user in users {
                let Some(at) = user["human"]["passwordChanged"].as_str() else {
                    continue;
                };
                let at: DateTime<Utc> = at.parse().context("a password's time")?;
                if at >= since {
                    changed.push(text(&user["userId"])?);
                }
            }
            read += users.len();
            if users.len() < PAGE {
                let all: usize = text(&answer["details"]["totalResult"])?.parse()?;
                ensure!(read >= all, "{read} users read of {all}");
                break;
            }
        }
        Ok(changed)
    }

    /// When each password of `user` was set, at least back to `since`, and by whom. The history holds none and no hash.
    async fn set(
        &self,
        user: &str,
        since: DateTime<Utc>,
    ) -> anyhow::Result<Vec<(DateTime<Utc>, String)>> {
        let path = format!("/management/v1/users/{user}/changes/_search");
        let answer = self
            .asked(&path, &json!({ "query": { "limit": PAGE } }))
            .await?;
        // Newest first.
        let lines = answer["result"].as_array().context("a history")?;
        let mut set = Vec::new();
        let mut whole = lines.len() < PAGE;
        for line in lines {
            let at: DateTime<Utc> = text(&line["changeDate"])?.parse()?;
            whole |= at < since;
            let kind = text(&line["eventType"]["key"])?;
            if kind.trim_start_matches("EventTypes.") == PASSWORD_SET {
                set.push((at, text(&line["editorId"]).unwrap_or_default()));
            }
        }
        ensure!(whole, "a history longer than one answer");
        Ok(set)
    }

    async fn asked(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        let answer = self
            .api
            .request(reqwest::Method::POST, path)
            .header("x-zitadel-orgid", &self.organization)
            .json(body)
            .send()
            .await
            .context("Zitadel did not answer")?;
        let status = answer.status();
        ensure!(status.is_success(), "Zitadel refused {path}: HTTP {status}");
        Ok(answer.json().await?)
    }
}

fn text(value: &Value) -> anyhow::Result<String> {
    Ok(value.as_str().context("not a text")?.to_owned())
}
