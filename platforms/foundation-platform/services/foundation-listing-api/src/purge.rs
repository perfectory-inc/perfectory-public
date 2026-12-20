//! A listing photo's purge from Cloudflare's cache (`listing_api.photo_purge` of the AWS contract).
//!
//! Cloudflare keeps a shown photo a year, so whatever hides one (a marker's delete here, the erasure run's deletes)
//! first sends its key to the purge queue, and this service takes the keys and purges every URL of each: the original
//! and each display size on each photo host, the prefixes infra/aws listing-api.tf derives from the front door's
//! contracts. A message is deleted only after Cloudflare took its URLs; one that keeps failing moves to the dead letter
//! queue, whose depth alarms. A key sent twice is purged twice, which is harmless.

use std::{collections::BTreeSet, time::Duration};

use anyhow::{bail, Context};
use serde_json::{json, Value};

/// SQS's batch calls take at most this many messages.
const SQS_BATCH: usize = 10;
/// Cloudflare's purge by URL takes at most this many URLs a call (every plan).
const PURGE_BATCH: usize = 100;

/// The queue and the zone a photo's URLs are purged from.
pub struct Purge {
    queue: aws_sdk_sqs::Client,
    queue_url: String,
    zone: String,
    token: String,
    prefixes: Vec<String>,
    http: reqwest::Client,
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
        let aws = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .load()
            .await;
        Ok(Self {
            queue: aws_sdk_sqs::Client::new(&aws),
            queue_url: queue_url.to_owned(),
            zone: zone.to_owned(),
            token: token.to_owned(),
            prefixes,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()?,
        })
    }

    /// Sends each of `keys` to the queue, before what hides it is deleted: a send that fails leaves the marker or
    /// photo for the next pass, which sends again.
    ///
    /// # Errors
    /// The queue refuses a message.
    pub async fn send(&self, keys: &[String]) -> anyhow::Result<()> {
        let keys: BTreeSet<&String> = keys.iter().collect();
        let keys: Vec<&String> = keys.into_iter().collect();
        for batch in keys.chunks(SQS_BATCH) {
            let mut call = self.queue.send_message_batch().queue_url(&self.queue_url);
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
            .receive_message()
            .queue_url(&self.queue_url)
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
            self.purge(batch).await?;
        }
        let mut call = self.queue.delete_message_batch().queue_url(&self.queue_url);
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

    async fn purge(&self, files: &[String]) -> anyhow::Result<()> {
        let response = self
            .http
            .post(format!(
                "https://api.cloudflare.com/client/v4/zones/{}/purge_cache",
                self.zone
            ))
            .bearer_auth(&self.token)
            .json(&json!({ "files": files }))
            .send()
            .await?;
        let status = response.status();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() || answer["success"] != Value::Bool(true) {
            bail!(
                "Cloudflare refused the purge ({status}): {}",
                answer["errors"]
            );
        }
        Ok(())
    }
}

/// Every URL of `keys`: each prefix and each key.
fn urls(prefixes: &[String], keys: &BTreeSet<&str>) -> Vec<String> {
    keys.iter()
        .flat_map(|key| prefixes.iter().map(move |prefix| format!("{prefix}{key}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_purged_at_each_prefix_once() {
        let prefixes = vec![
            "https://a.example.test/".to_owned(),
            "https://a.example.test/cdn-cgi/image/width=400,fit=scale-down,format=webp/".to_owned(),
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
                "https://a.example.test/media/listing-photo/sha256/b.jpg",
                "https://a.example.test/cdn-cgi/image/width=400,fit=scale-down,format=webp/media/listing-photo/sha256/b.jpg",
            ]
        );
    }
}
