//! Takes the identity service's record of staff rights into the audit chain, every hour.
//!
//! The record is written first in the identity service's own database, before a right changes; the chain holds its rows
//! beside every other change of the platform and is witnessed outside. The identity service answers on this task's
//! loopback alone, so what reads it is this service and not the audit importer's run.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context as _};
use catalog_application::ports::{AuditAppend, AuditEventFilter, AuditEventStore};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_identity_token::parse_secure_endpoint_url;
use reqwest::{Client, Url};
use serde::Deserialize;
use uuid::Uuid;

/// The secret the identity service knows this reader by.
const READER_ENV: &str = "IDENTITY_AUDIT_READER";

const EVENTS: &str = "/identity/v1/staff-audit-events";
const SOURCE: &str = "identity";
const EVERY: Duration = Duration::from_hours(1);
const AGAIN: Duration = Duration::from_mins(5);
/// The looks that fail in a row before that is told: the identity service is away for minutes when it is deployed.
const FAILURES: u32 = 3;
/// How far back over the chain's newest row a look asks: a row can be seen after one that is younger. What the chain has
/// already is not added again.
const BACK: TimeDelta = TimeDelta::days(1);

/// The identity service's record, and the chain its rows go into.
pub struct StaffRightsAudit {
    client: Client,
    events: Url,
    secret: String,
    chain: Arc<dyn AuditEventStore>,
}

#[derive(Deserialize)]
struct Page {
    items: Vec<Row>,
    more: bool,
}

#[derive(Deserialize)]
struct Row {
    event_id: Uuid,
    occurred_at: DateTime<Utc>,
    action: String,
    operation: String,
    actor_kind: String,
    actor_staff_id: Option<Uuid>,
    actor_subject: Option<String>,
    object_type: String,
    object_id: String,
    before: Option<serde_json::Value>,
    after: Option<serde_json::Value>,
    reason: Option<String>,
    result: String,
    error: Option<String>,
    change_id: Uuid,
}

impl From<Row> for AuditAppend {
    fn from(row: Row) -> Self {
        Self {
            event_id: row.event_id,
            occurred_at: row.occurred_at,
            source: SOURCE.to_owned(),
            source_event_id: row.event_id.to_string(),
            action: row.action,
            operation: row.operation,
            actor_kind: row.actor_kind,
            actor_staff_id: row.actor_staff_id,
            actor_subject: row.actor_subject,
            object_type: row.object_type,
            object_id: row.object_id,
            before: row.before,
            after: row.after,
            reason: row.reason,
            applied_via: None,
            result: row.result,
            error: row.error,
            change_id: Some(row.change_id),
            request_id: None,
        }
    }
}

impl StaffRightsAudit {
    /// The record at the identity service of `base_url`, read with `secret`, for `chain`.
    pub fn new(
        base_url: &str,
        secret: String,
        chain: Arc<dyn AuditEventStore>,
    ) -> anyhow::Result<Self> {
        ensure!(!secret.trim().is_empty(), "{READER_ENV} is blank");
        let events = parse_secure_endpoint_url(base_url)
            .ok()
            .and_then(|base| base.join(EVENTS).ok())
            .context("IDENTITY_API_BASE_URL is not a secure URL")?;
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            events,
            secret,
            chain,
        })
    }

    /// Takes what is new every hour, for as long as the service runs.
    pub async fn run(self) {
        let mut failed = 0;
        let mut whole = true;
        loop {
            let wait = match self.take(whole).await {
                Ok(added) => {
                    whole = false;
                    tracing::info!(added, "staff rights' record taken into the audit chain");
                    failed = 0;
                    EVERY
                }
                Err(error) => {
                    failed += 1;
                    let error = format!("{error:#}");
                    if failed % FAILURES == 0 {
                        tracing::error!(
                            error,
                            "staff rights' record does not reach the audit chain"
                        );
                    } else {
                        tracing::warn!(
                            error,
                            "staff rights' record is taken into the audit chain again"
                        );
                    }
                    AGAIN
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Adds the rows the chain does not hold yet; answers how many. A start's first look reads the `whole` record: a
    /// row recorded late keeps the moment it tells of, which lies before the chain's newest.
    async fn take(&self, whole: bool) -> anyhow::Result<usize> {
        let mut since = if whole {
            DateTime::UNIX_EPOCH
        } else {
            let newest = AuditEventFilter {
                source: Some(SOURCE.to_owned()),
                limit: 1,
                ..AuditEventFilter::default()
            };
            self.chain
                .page(&newest)
                .await?
                .first()
                .map_or(DateTime::UNIX_EPOCH, |event| event.occurred_at - BACK)
        };
        let mut added = 0;
        loop {
            let page = self.page(since).await?;
            let last = page.items.last().map(|row| row.occurred_at);
            for row in page.items {
                added += usize::from(self.chain.append(&row.into()).await?.is_some());
            }
            if !page.more {
                return Ok(added);
            }
            match last {
                Some(last) if last > since => since = last,
                _ => bail!("a whole page of one moment"),
            }
        }
    }

    async fn page(&self, since: DateTime<Utc>) -> anyhow::Result<Page> {
        self.client
            .get(self.events.clone())
            .query(&[("since", since.to_rfc3339())])
            .bearer_auth(&self.secret)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
            .context("the identity service's answer")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::state::MemoryAuditStore;

    fn row(id: u128, at: &str) -> serde_json::Value {
        json!({
            "event_id": Uuid::from_u128(id), "occurred_at": at, "action": "staff.roles", "operation": "modify",
            "actor_kind": "staff", "actor_staff_id": Uuid::from_u128(7), "actor_subject": "11",
            "object_type": "staff_account", "object_id": "22", "before": {"roles": []},
            "after": {"roles": ["Admin"]}, "reason": "합성", "result": "succeeded", "error": null,
            "change_id": Uuid::from_u128(9)
        })
    }

    #[tokio::test]
    async fn every_page_of_the_record_goes_into_the_chain_as_it_is() -> anyhow::Result<()> {
        let identity = MockServer::start().await;
        for (since, answer) in [
            (
                "1970-01-01T00:00:00+00:00",
                json!({"items": [row(1, "2027-01-01T00:00:00Z")], "more": true}),
            ),
            (
                "2027-01-01T00:00:00+00:00",
                json!({"items": [row(2, "2027-01-02T00:00:00Z")], "more": false}),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(EVENTS))
                .and(query_param("since", since))
                .and(header("authorization", "Bearer synthetic-reader"))
                .respond_with(ResponseTemplate::new(200).set_body_json(answer))
                .expect(1)
                .mount(&identity)
                .await;
        }
        let chain = Arc::new(MemoryAuditStore::default());
        let audit = StaffRightsAudit::new(
            &identity.uri(),
            "synthetic-reader".to_owned(),
            chain.clone(),
        )?;
        assert_eq!(audit.take(true).await?, 2);
        let appended = chain
            .appended
            .lock()
            .map_err(|_| anyhow::anyhow!("poisoned"))?
            .clone();
        assert_eq!(
            appended
                .iter()
                .map(|event| event.event_id.as_u128())
                .collect::<Vec<_>>(),
            [1, 2]
        );
        let first = appended.first().context("a row")?;
        assert_eq!(first.source, "identity");
        assert_eq!(first.actor_subject.as_deref(), Some("11"));
        assert_eq!(first.before, Some(json!({"roles": []})));
        Ok(())
    }
}
