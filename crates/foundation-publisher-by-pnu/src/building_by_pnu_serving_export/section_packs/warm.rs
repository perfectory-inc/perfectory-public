//! Pack heads warmed after a publish.
//!
//! A pack's first read in a colo takes its head from R2: on the 2026-12-11 cold load test the
//! panel's first PNU of a dong spent ~0.7 s there, and the cold scenario asks only for dongs nobody
//! read. Right after a publish switches the lane's manifest, the publish command asks the live
//! hostname for one document of every pack it wrote, as any visitor does: the placed Worker leaves
//! the heads it read (the dong's `places` entries, the pack and those it goes over) in its colo's edge cache,
//! which every isolate there shares (`packs.ts` `readPack`). The document is a real one, by the path the bake
//! recorded (`PackEntry::path`): a number no place holds is answered from the `places` index alone and reads
//! no document pack.

use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::{stream, StreamExt as _};
use reqwest::{header::ACCEPT_ENCODING, StatusCode};

use crate::by_pnu_gateway_contract::ByPnuLane;

/// Reads in flight at once: a whole generation's ~19,000 packs in a few minutes, a load the placed
/// Worker and R2 take as about 64 visitors.
const CONCURRENCY: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Failures named in the report; the count holds every one.
const NAMED_FAILURES: usize = 20;

/// What one warm left.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Warmed {
    /// Packs whose heads the live hostname read.
    pub heads_warmed: u64,
    /// Packs whose read failed: their first visitor reads the heads from R2.
    pub heads_unwarmed: u64,
    /// The first failures, each `<url>: <class>`.
    pub failures: Vec<String>,
}

/// Asks for each of `paths`; a failure is counted in what it returns, never raised: the packs are
/// served either way.
pub async fn after_publish(lane: ByPnuLane, paths: &BTreeSet<String>) -> Warmed {
    warm(lane, paths).await.unwrap_or_else(|error| Warmed {
        heads_warmed: 0,
        heads_unwarmed: 1,
        failures: vec![format!("{error:#}")],
    })
}

/// Reads every path once from the lane's live hostname.
///
/// # Errors
/// Returns an error when the contract names no hostname for the lane or the client cannot be built;
/// a failed read is counted, not raised.
async fn warm(lane: ByPnuLane, paths: &BTreeSet<String>) -> anyhow::Result<Warmed> {
    let policy = lane.policy()?;
    let base = format!(
        "https://{}{}",
        policy.public_hostname, policy.request_path.prefix
    );
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()?;
    // Owned URLs and a cloned client: the publish's future is sent across threads, and a stream
    // of futures borrowing `paths` is not `Send` for every lifetime.
    let urls = paths
        .iter()
        .map(|path| format!("{base}{path}"))
        .collect::<Vec<_>>();
    let reads = stream::iter(urls)
        .map(|url| {
            let client = client.clone();
            async move {
                read(&client, &url)
                    .await
                    .map_err(|class| format!("{url}: {class}"))
            }
        })
        .buffer_unordered(CONCURRENCY)
        .collect::<Vec<_>>()
        .await;
    Ok(tally(reads))
}

fn tally(reads: Vec<Result<(), String>>) -> Warmed {
    let mut warmed = Warmed::default();
    for read in reads {
        match read {
            Ok(()) => warmed.heads_warmed += 1,
            Err(failure) => {
                warmed.heads_unwarmed += 1;
                if warmed.failures.len() < NAMED_FAILURES {
                    warmed.failures.push(failure);
                }
            }
        }
    }
    warmed
}

async fn read(client: &reqwest::Client, url: &str) -> Result<(), String> {
    let response = client
        .get(url)
        .header(ACCEPT_ENCODING, "gzip")
        .send()
        .await
        .map_err(|error| format!("request: {error}"))?;
    let status = response.status();
    response
        .bytes()
        .await
        .map_err(|error| format!("body: {error}"))?;
    // A number whose place has no document in this lane answers 404, after the heads were read all the same.
    if status.is_success() || status == StatusCode::NOT_FOUND {
        Ok(())
    } else {
        Err(format!("http-{}", status.as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The publish command runs inside the publisher's boxed, sent future (`main.rs`).
    #[allow(dead_code)]
    fn the_publish_that_warms_is_send(lane: ByPnuLane) {
        fn send<T: Send>(_: T) {}
        send(super::super::publish::run(lane));
    }

    #[test]
    fn a_failed_read_is_counted_and_the_first_are_named() {
        let reads = (0..25)
            .map(|n| {
                if n % 5 == 0 {
                    Ok(())
                } else {
                    Err(format!("u{n}: http-503"))
                }
            })
            .collect();
        let warmed = tally(reads);
        assert_eq!((warmed.heads_warmed, warmed.heads_unwarmed), (5, 20));
        assert_eq!(warmed.failures.len(), NAMED_FAILURES);
        assert_eq!(warmed.failures[0], "u1: http-503");
    }
}
