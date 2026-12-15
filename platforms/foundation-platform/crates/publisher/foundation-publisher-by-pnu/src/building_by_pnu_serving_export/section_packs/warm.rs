//! Pack heads warmed after a publish (root ADR-0154, 2026-12-15 addendum, W139d).
//!
//! A pack's first read in a colo takes its head from R2: on the 2026-12-11 cold load test the
//! panel's first PNU of a dong spent ~0.7 s there, and the cold scenario asks only for dongs nobody
//! read. Right after a publish switches the lane to the packs a run wrote, the run reads each of
//! those packs once through the live hostname, by the pack's first key: the placed Worker answers it
//! as any visitor's request and leaves the head in its colo's edge cache, which every isolate there
//! shares (`packs.ts` `readPack`). Only the packs the run wrote are read: a patch warms its patch
//! packs, a generation every pack; an unchanged pack keeps the copy it had.

use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::{stream, StreamExt as _};
use reqwest::{header::ACCEPT_ENCODING, StatusCode};
use serde_json::Value;

use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::r2_layout::by_pnu_packs;

/// Reads in flight at once: ~19,000 packs of a generation in a few minutes, a load the placed
/// Worker and R2 take as about 64 visitors.
const CONCURRENCY: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Failures named in the report; the count holds every one.
const NAMED_FAILURES: usize = 20;

/// What one warm left.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Warmed {
    /// Packs whose head the live hostname read.
    pub warmed: u64,
    /// Packs whose read failed: their first visitor reads the head from R2.
    pub unwarmed: u64,
    /// The first failures, each `<url>: <class>`.
    pub failures: Vec<String>,
}

/// One key of every pack the shard summaries name (`packs[].first_key`), each once: packs of the
/// lane's sections that share a unit share a first key, and one request reads them all.
#[must_use]
pub fn warm_keys<'a>(summaries: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    summaries
        .into_iter()
        .flat_map(|summary| summary["packs"].as_array().into_iter().flatten())
        .filter_map(|pack| pack["first_key"].as_str().map(str::to_owned))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Reads every key's document once from the lane's live hostname.
///
/// # Errors
/// Returns an error when the contract names no hostname for the lane or the client cannot be built;
/// a failed read is counted, not raised.
pub async fn warm(lane: ByPnuLane, keys: &[String]) -> anyhow::Result<Warmed> {
    let policy = lane.policy()?;
    let base = format!(
        "https://{}{}",
        policy.public_hostname, policy.request_path.prefix
    );
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()?;
    let reads = stream::iter(keys)
        .map(|key| {
            let url = format!("{base}{}", by_pnu_packs::request_path_of(key));
            let client = &client;
            async move {
                read(client, &url)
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
            Ok(()) => warmed.warmed += 1,
            Err(failure) => {
                warmed.unwarmed += 1;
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
    // A first key the pack holds as a tombstone answers 404, after the head was read all the same.
    if status.is_success() || status == StatusCode::NOT_FOUND {
        Ok(())
    } else {
        Err(format!("http-{}", status.as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pack_s_first_key_is_read_once() {
        let summaries = [
            serde_json::json!({"packs": [
                {"section": "a", "first_key": "9999910100100010000"},
                {"section": "b", "first_key": "9999910100100010000"},
                {"section": "a", "first_key": "9999910200100010000"},
                {"section": "a"}
            ]}),
            serde_json::json!({"packs": [{"section": "a", "first_key": "9999910300100010000"}]}),
            serde_json::json!({}),
        ];
        assert_eq!(
            warm_keys(&summaries),
            [
                "9999910100100010000",
                "9999910200100010000",
                "9999910300100010000"
            ]
        );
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
        assert_eq!((warmed.warmed, warmed.unwarmed), (5, 20));
        assert_eq!(warmed.failures.len(), NAMED_FAILURES);
        assert_eq!(warmed.failures[0], "u1: http-503");
    }
}
