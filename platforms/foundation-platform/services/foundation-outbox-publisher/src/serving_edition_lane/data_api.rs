//! The data API as a run asks it, from inside, where each of its tasks has an address of its own.

use std::{net::SocketAddr, time::Duration};

use anyhow::bail;
use bytes::Bytes;
use foundation_publisher_core::serving_edition::policy;
use foundation_serving_files::customer::Service;
use foundation_shared_kernel::settings;
use reqwest::StatusCode;
use tokio::{net::lookup_host, time::sleep};

use super::PREFIX;

/// How long one answer may take: the service gives one up after three seconds.
const ANSWER: Duration = Duration::from_secs(10);
/// How often a question is asked until it is answered, and how often whether an edition is open. A task that is asked of
/// one it has not open looks for it within 15 s and reads it in a few more.
const ASKINGS: usize = 5;
const OPENINGS: usize = 24;
const PAUSE: Duration = Duration::from_secs(5);
/// What every task answers once it has an edition open.
const EDITION: &str = "/v1/edition";

/// The data API's tasks.
pub(super) struct DataApi {
    client: reqwest::Client,
    /// The name and the port they answer at, an address for each.
    at: String,
    /// What names the state of the edition that is asked of.
    header: &'static str,
    /// How long a run waits before it asks again.
    pause: Duration,
}

impl DataApi {
    /// The service the contract names (`data_api.internal`).
    ///
    /// # Errors
    /// A setting of its address is missing.
    pub(super) fn from_env() -> anyhow::Result<Self> {
        let setting = |name: &str| settings::required(&format!("{PREFIX}_{name}"));
        let (name, domain) = (setting("DATA_API")?, setting("DATA_API_DOMAIN")?);
        Ok(Self {
            client: reqwest::Client::builder().timeout(ANSWER).build()?,
            at: format!("{name}.{domain}:{}", setting("DATA_API_PORT")?),
            header: &policy()?.next_header,
            pause: PAUSE,
        })
    }

    async fn get(&self, at: &str, path: &str, state: &str) -> reqwest::Result<(StatusCode, Bytes)> {
        let asked = self.client.get(format!("http://{at}{path}"));
        let answer = asked.header(self.header, state).send().await?;
        Ok((answer.status(), answer.bytes().await?))
    }

    /// Whether each of `tasks` answers from an edition in this `state`. One that does not answer may yet, and each opens
    /// it once it is asked.
    async fn every_one_opens(&self, tasks: &[SocketAddr], state: &str) -> bool {
        let mut open = !tasks.is_empty();
        for task in tasks {
            let answer = self.get(&task.to_string(), EDITION, state).await;
            open &= answer.is_ok_and(|(status, _)| status == StatusCode::OK);
        }
        open
    }
}

impl Service for DataApi {
    async fn opens(&self, state: &str) -> anyhow::Result<bool> {
        for asking in 0..OPENINGS {
            if asking > 0 {
                sleep(self.pause).await;
            }
            // While none runs the name has no address.
            let tasks: Vec<_> = lookup_host(&self.at).await.into_iter().flatten().collect();
            if self.every_one_opens(&tasks, state).await {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn ask(&self, path: &str, state: &str) -> anyhow::Result<Option<Bytes>> {
        let mut why = String::new();
        for asking in 0..ASKINGS {
            if asking > 0 {
                sleep(self.pause).await;
            }
            why = match self.get(&self.at, path, state).await {
                Ok((StatusCode::OK, body)) => return Ok(Some(body)),
                Ok((StatusCode::NOT_FOUND, _)) => return Ok(None),
                Ok((status, _)) => status.to_string(),
                // The address may hold a parcel's number, which is not for the logs.
                Err(error) => error.without_url().to_string(),
            };
        }
        bail!("the data API was asked {ASKINGS} times and did not answer: {why}")
    }
}

#[cfg(test)]
mod tests;
