//! Pack heads warmed after a publish (root ADR-0154, 2026-12-15 addendum, W139d).
//!
//! A pack's first read in a colo takes its head from R2: on the 2026-12-11 cold load test the
//! panel's first PNU of a dong spent ~0.7 s there, and the cold scenario asks only for dongs nobody
//! read. Right after a publish switches the lane's manifest, the publish command reads every unit
//! the new state serves once through the live hostname: the placed Worker answers it as any
//! visitor's request and leaves the heads it read (the unit's patches and its base, in every section)
//! in its colo's edge cache, which every isolate there shares (`packs.ts` `readPack`). The key is
//! made up: the unit's dong padded to a PNU the parts index puts in that unit; a key no pack holds
//! answers 404 after the heads were read. A publish warms every unit, changed or not, so a head the
//! edge evicted since the last publish is read again.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{ensure, Context as _};
use futures_util::{stream, StreamExt as _};
use reqwest::{header::ACCEPT_ENCODING, StatusCode};

use super::read::read_parts;
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_section_pack_manifest::SectionPacksState;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::r2_layout::by_pnu_packs::{self, Parts};

/// Reads in flight at once: ~19,000 units of a lane in a few minutes, a load the placed Worker and
/// R2 take as about 64 visitors.
const CONCURRENCY: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Failures named in the report; the count holds every one.
const NAMED_FAILURES: usize = 20;
/// The legal dong code's digits: a unit's dong is padded to them before the made-up lot number.
const DONG_DIGITS: usize = 10;

/// What one warm left.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Warmed {
    /// Units whose heads the live hostname read.
    pub heads_warmed: u64,
    /// Units whose read failed: their first visitor reads the heads from R2.
    pub heads_unwarmed: u64,
    /// The first failures, each `<url>: <class>`.
    pub failures: Vec<String>,
}

/// Warms every unit `state` serves; a failure is counted in what it returns, never raised: the
/// packs are served either way.
pub async fn after_publish(
    lane: ByPnuLane,
    store: &ByPnuServingStore,
    state: &SectionPacksState,
) -> Warmed {
    let warmed = match served_keys(lane, store, state).await {
        Ok(keys) => warm(lane, &keys).await,
        Err(error) => Err(error),
    };
    warmed.unwrap_or_else(|error| Warmed {
        heads_warmed: 0,
        heads_unwarmed: 1,
        failures: vec![format!("{error:#}")],
    })
}

/// One key per unit `state` serves, in any section: each base pack's unit and every unit of a
/// patch's dongs, each as a PNU the section's parts index puts in that unit.
///
/// # Errors
/// Returns an error when a listing or a parts index cannot be read.
pub async fn served_keys(
    lane: ByPnuLane,
    store: &ByPnuServingStore,
    state: &SectionPacksState,
) -> anyhow::Result<Vec<String>> {
    let mut keys = BTreeSet::new();
    for section in &state.sections {
        let parts = match &section.parts {
            Some(named) => {
                read_parts(store, lane, &section.name, section.generation, named).await?
            }
            None => Parts::default(),
        };
        for key in store
            .list_pack_keys(&section.name, section.generation, None)
            .await?
        {
            let unit = by_pnu_packs::parse_pack_key(lane, &key)
                .with_context(|| format!("{key} is not a pack key of the lane"))?
                .unit;
            keys.insert(key_of_unit(&unit, &parts)?);
        }
        for dong in state.patches.iter().flat_map(|patch| {
            patch
                .units
                .iter()
                .chain(patch.index_units.values().flatten())
        }) {
            for unit in parts.units_of_dong(dong)? {
                keys.insert(key_of_unit(&unit, &parts)?);
            }
        }
    }
    Ok(keys.into_iter().collect())
}

/// A PNU `parts` puts in `unit`: its dong padded to a legal dong code, a land lot (`1`), and the
/// first lot number whose part hash lands in the unit's part.
fn key_of_unit(unit: &str, parts: &Parts) -> anyhow::Result<String> {
    let dong = by_pnu_packs::dong_of(unit);
    ensure!(
        dong.len() <= DONG_DIGITS,
        "unit {unit} is longer than a legal dong code"
    );
    let width = DONG_DIGITS;
    // A dong of K parts finds its part within a few times K lot numbers.
    (0..1_000_000_u32)
        .map(|lot| format!("{dong:0<width$}1{lot:08}"))
        .find(|key| parts.unit_of(key).is_ok_and(|found| found == unit))
        .with_context(|| format!("no lot number puts a PNU in {unit}"))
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
    // Owned URLs and a cloned client: the publish's future is sent across threads, and a stream
    // of futures borrowing `keys` is not `Send` for every lifetime.
    let urls = keys
        .iter()
        .map(|key| format!("{base}{}", by_pnu_packs::request_path_of(key)))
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
    // A made-up key no pack holds answers 404, after the unit's heads were read all the same.
    if status.is_success() || status == StatusCode::NOT_FOUND {
        Ok(())
    } else {
        Err(format!("http-{}", status.as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn a_made_up_key_lands_in_its_unit_and_is_a_pnu() -> anyhow::Result<()> {
        let parts = Parts::new(BTreeMap::from([("9999910100".to_owned(), 3)]))?;
        assert_eq!(key_of_unit("9999910200", &parts)?, "9999910200100000000");
        for part in 0..3 {
            let unit = format!("9999910100-{part}");
            let key = key_of_unit(&unit, &parts)?;
            assert_eq!(parts.unit_of(&key)?, unit);
            assert_eq!(key.len(), 19);
            assert_eq!(
                &key[10..11],
                "1",
                "a land lot, as the gateway's PNU pattern wants"
            );
        }
        Ok(())
    }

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
