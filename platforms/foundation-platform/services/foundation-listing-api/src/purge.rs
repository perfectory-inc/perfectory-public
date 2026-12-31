//! A listing photo's purge from Cloudflare's cache (`listing_api.photo_purge` of the AWS contract).
//!
//! Cloudflare keeps a shown photo a year, so whatever hides one (a marker's delete here, the erasure run's deletes)
//! first sends its key to the purge queue, and this service takes the keys and purges every URL of each: each display
//! size on each photo host, the prefixes infra/aws listing-api.tf derives from the front door's
//! contracts. A message is deleted only after Cloudflare took its URLs; one that keeps failing moves to the dead letter
//! queue, whose depth alarms. A key sent twice is purged twice, which is harmless.

use std::{collections::BTreeSet, time::Duration};

use anyhow::{bail, Context};
use outbound_http_infrastructure::{
    execute_retryable, AttemptError, OutboundHttpError, ResilienceAudit, ResilienceCtx,
    ResiliencePolicy,
};
use serde_json::{json, Value};

/// SQS's batch calls take at most this many messages.
const SQS_BATCH: usize = 10;
/// Cloudflare's purge by URL takes at most this many URLs a call (every plan).
const PURGE_BATCH: usize = 100;
/// A call Cloudflare asks to wait is sent again within this, about 15 seconds of waits: well inside the queue's
/// visibility timeout, so another task rarely takes the same keys meanwhile.
const RETRY: ResiliencePolicy = ResiliencePolicy {
    max_attempts: 5,
    initial_backoff: Duration::from_secs(1),
    max_backoff: Duration::from_secs(8),
    ..outbound_http_infrastructure::ICEBERG
};

/// The queue of the keys to purge, which whatever hides a file sends to.
pub struct Queue {
    client: aws_sdk_sqs::Client,
    url: String,
}

/// The queue and the zone a photo's URLs are purged from.
pub struct Purge {
    queue: Queue,
    endpoint: String,
    token: String,
    prefixes: Vec<String>,
    http: reqwest::Client,
}

impl Queue {
    /// The queue at `url`, reached as this task.
    pub async fn open(url: &str) -> Self {
        let aws = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .load()
            .await;
        Self {
            client: aws_sdk_sqs::Client::new(&aws),
            url: url.to_owned(),
        }
    }

    /// Sends each of `keys` once.
    ///
    /// # Errors
    /// The queue refuses a message.
    pub async fn send(&self, keys: &[String]) -> anyhow::Result<()> {
        let keys: BTreeSet<&String> = keys.iter().collect();
        let keys: Vec<&String> = keys.into_iter().collect();
        for batch in keys.chunks(SQS_BATCH) {
            let mut call = self.client.send_message_batch().queue_url(&self.url);
            for (at, key) in batch.iter().enumerate() {
                call = call.entries(
                    aws_sdk_sqs::types::SendMessageBatchRequestEntry::builder()
                        .id(at.to_string())
                        .message_body(key.as_str())
                        .build()?,
                );
            }
            let answer = call.send().await.map_err(|error| {
                anyhow::anyhow!("{}", aws_sdk_sqs::error::DisplayErrorContext(error))
            })?;
            if let Some(failed) = answer.failed().first() {
                bail!(
                    "{} photo purge(s) not queued: {} {}",
                    answer.failed().len(),
                    failed.code(),
                    failed.message().unwrap_or_default()
                );
            }
        }
        Ok(())
    }
}

impl Purge {
    /// The purge of `queue_url` into `zone`'s cache with `token`, each key's URLs its prefixes (`prefixes`, a JSON
    /// array) and the key.
    ///
    /// # Errors
    /// `prefixes` is no JSON array of URL prefixes.
    pub async fn new(
        queue_url: &str,
        zone: &str,
        token: &str,
        prefixes: &str,
    ) -> anyhow::Result<Self> {
        let prefixes: Vec<String> =
            serde_json::from_str(prefixes).context("the purge prefixes are no JSON array")?;
        if prefixes.is_empty()
            || prefixes
                .iter()
                .any(|prefix| !prefix.starts_with("https://"))
        {
            bail!("the purge prefixes are empty or one is no https URL");
        }
        Ok(Self {
            queue: Queue::open(queue_url).await,
            endpoint: format!("https://api.cloudflare.com/client/v4/zones/{zone}/purge_cache"),
            token: token.to_owned(),
            prefixes,
            http: service_shell::outward(crate::SERVICE)?
                .timeout(Duration::from_secs(30))
                .build()?,
        })
    }

    /// [`Queue::send`], before what hides the keys is deleted: a send that fails leaves the marker or
    /// photo for the next pass, which sends again.
    ///
    /// # Errors
    /// The queue refuses a message.
    pub async fn send(&self, keys: &[String]) -> anyhow::Result<()> {
        self.queue.send(keys).await
    }

    /// Takes the queue's keys and purges them, for as long as the service runs.
    pub async fn run(&self) {
        loop {
            if let Err(error) = self.once().await {
                tracing::error!(error = format!("{error:#}"), "a photo purge failed");
                // The messages come back after the queue's visibility timeout; wait a long poll before asking again.
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
        }
    }

    /// One long poll (the queue's receive wait): purges every URL of the keys it takes, then deletes their messages.
    async fn once(&self) -> anyhow::Result<()> {
        let received = self
            .queue
            .client
            .receive_message()
            .queue_url(&self.queue.url)
            .max_number_of_messages(i32::try_from(SQS_BATCH)?)
            .send()
            .await
            .map_err(|error| {
                anyhow::anyhow!("{}", aws_sdk_sqs::error::DisplayErrorContext(error))
            })?;
        let messages = received.messages();
        if messages.is_empty() {
            return Ok(());
        }
        let keys: BTreeSet<&str> = messages
            .iter()
            .filter_map(|message| message.body())
            .collect();
        for batch in urls(&self.prefixes, &keys).chunks(PURGE_BATCH) {
            purge(&self.http, &self.endpoint, &self.token, batch).await?;
        }
        let mut call = self
            .queue
            .client
            .delete_message_batch()
            .queue_url(&self.queue.url);
        for (at, message) in messages.iter().enumerate() {
            call = call.entries(
                aws_sdk_sqs::types::DeleteMessageBatchRequestEntry::builder()
                    .id(at.to_string())
                    .receipt_handle(message.receipt_handle().unwrap_or_default())
                    .build()?,
            );
        }
        // A message not deleted comes back and is purged again, which is harmless.
        call.send().await.map_err(|error| {
            anyhow::anyhow!("{}", aws_sdk_sqs::error::DisplayErrorContext(error))
        })?;
        tracing::info!(photos = keys.len(), "photos purged from the edge cache");
        Ok(())
    }
}

/// Purges `files` at `endpoint`, asking again when Cloudflare is busy or limits the rate.
///
/// Its success means Cloudflare took the request, not that a copy is gone; the copies the gateway puts under these URLs
/// (`caches.default`) were seen to leave, 30 of 30 in one data centre on 2026-12-23.
async fn purge(
    http: &reqwest::Client,
    endpoint: &str,
    token: &str,
    files: &[String],
) -> anyhow::Result<()> {
    let audit = ResilienceAudit::new("api.cloudflare.com");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &RETRY,
        audit: &audit,
    };
    execute_retryable(&ctx, || async {
        let response = http
            .post(endpoint)
            .bearer_auth(token)
            .json(&json!({ "files": files }))
            .send()
            .await
            .map_err(|error| AttemptError::transport(format!("the purge: {error}"), &error))?;
        let (status, headers) = (response.status(), response.headers().clone());
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        let refused = format!(
            "Cloudflare refused the purge ({status}): {}",
            answer["errors"]
        );
        if !status.is_success() {
            return Err(AttemptError::status(refused, status, &headers));
        }
        if answer["success"] != Value::Bool(true) {
            return Err(OutboundHttpError::new(refused).into());
        }
        Ok(())
    })
    .await?;
    Ok(())
}

/// Every URL of `keys`: each prefix and each key.
fn urls(prefixes: &[String], keys: &BTreeSet<&str>) -> Vec<String> {
    keys.iter()
        .flat_map(|key| prefixes.iter().map(move |prefix| format!("{prefix}{key}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    use super::*;

    #[test]
    fn a_key_is_purged_at_each_prefix_once() {
        let prefixes = vec![
            "https://b.example.test/media/sized/width=400,fit=scale-down,format=webp,metadata=none/".to_owned(),
            "https://a.example.test/media/sized/width=400,fit=scale-down,format=webp,metadata=none/".to_owned(),
        ];
        let keys: BTreeSet<&str> = [
            "media/listing-photo/sha256/b.jpg",
            "media/listing-photo/sha256/b.jpg",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            urls(&prefixes, &keys),
            [
                "https://b.example.test/media/sized/width=400,fit=scale-down,format=webp,metadata=none/media/listing-photo/sha256/b.jpg",
                "https://a.example.test/media/sized/width=400,fit=scale-down,format=webp,metadata=none/media/listing-photo/sha256/b.jpg",
            ]
        );
    }

    #[tokio::test]
    async fn a_purge_told_to_wait_is_sent_again_and_a_refused_one_is_not() -> anyhow::Result<()> {
        let edge = MockServer::start().await;
        let limited = json!({ "success": false, "errors": [{ "code": 1134 }] });
        Mock::given(path("/limited"))
            .respond_with(ResponseTemplate::new(429).set_body_json(&limited))
            .up_to_n_times(1)
            .expect(1)
            .mount(&edge)
            .await;
        Mock::given(path("/limited"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "success": true })))
            .expect(1)
            .mount(&edge)
            .await;
        Mock::given(path("/refused"))
            .respond_with(ResponseTemplate::new(400).set_body_json(&limited))
            .expect(1)
            .mount(&edge)
            .await;
        let http = service_shell::outward(crate::SERVICE)?.build()?;
        let files = ["https://a.example.test/photo".to_owned()];
        purge(&http, &format!("{}/limited", edge.uri()), "token", &files).await?;
        let refused = purge(&http, &format!("{}/refused", edge.uri()), "token", &files).await;
        assert!(refused.is_err());
        Ok(())
    }
}
