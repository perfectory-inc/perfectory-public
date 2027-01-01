//! Work the service does once a day for as long as it runs.

use std::{future::Future, time::Duration};

use serde_json::Value;

const DAY: Duration = Duration::from_hours(24);
/// How soon after the start the work is first done, and how soon it is tried again when it failed.
const SOON: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_mins(10);
/// The failures in a row before they are told as an ERROR: what the work asks is away for minutes when it is deployed.
const FAILURES: u32 = 3;

/// Does `work` soon and then every day, telling what came of it as `done`.
pub async fn every_day<Doing>(done: &'static str, work: impl Fn() -> Doing)
where
    Doing: Future<Output = anyhow::Result<Value>>,
{
    let (mut wait, mut failed) = (SOON, 0);
    loop {
        tokio::time::sleep(wait).await;
        match work().await {
            Ok(found) => {
                tracing::info!(%found, "{done}");
                (wait, failed) = (DAY, 0);
            }
            Err(error) => {
                failed += 1;
                let error = format!("{error:#}");
                if failed % FAILURES == 0 {
                    tracing::error!(work = done, error, "a day's work fails again and again");
                } else {
                    tracing::warn!(work = done, error, "a day's work is tried again");
                }
                wait = AGAIN;
            }
        }
    }
}
