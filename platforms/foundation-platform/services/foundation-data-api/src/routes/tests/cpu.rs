//! What a question costs the processor, on tables as large as the country's.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use axum::http::StatusCode;
use axum::routing::get as got;
use axum::Router;
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};

use super::deals::{land, sold};
use super::{edition, get, opening_beside, BORN_IN, LAND, MERGED, PNU};
use crate::deals::{deals, DealZones};
use crate::serving::shelf::dataset;
use crate::serving::{DEAL_CELL, FACILITY, PARCEL, PARCEL_ID, PARCEL_NUMBER, REGION, STORE};

/// How often each is asked. The clock moves by the millisecond, so they are timed together.
const TIMES: u64 = 20;

/// The most a question may cost, in microseconds of an unoptimised build, the bucket's side of it too: some three times
/// what it did when this was written. One that costs more does work again that an edition did when it was opened.
const LIMITS: [(&str, u64); 12] = [
    ("/v1/parcels/9999910100100120003", 7_000),
    ("/v1/parcels/00000000-0000-5000-8000-000000000004", 7_000),
    ("/v1/places/00000000-0000-5000-8000-000000000001", 6_000),
    ("/v1/places:lookup?pnu=9999910100100120003", 4_000),
    ("/v1/parcels/9999910100100120003/nearby", 25_000),
    ("/v1/regions", 1_000),
    ("/v1/regions:lookup?codes=9999910100", 1_000),
    ("/v1/complexes", 1_000),
    ("/v1/edition", 1_000),
    ("/v1/deals?kind=land&legal_dong_code=9999910000", 150_000),
    (
        "/v1/deals?kind=land&legal_dong_code=9999910000&year=2098",
        100_000,
    ),
    ("/v1/deals/cells/14/13977/6426", 20_000),
];

/// How many microseconds this thread has run.
fn spent() -> Result<u64> {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat")?;
    let nanos: u64 = text.split_whitespace().next().context("no time")?.parse()?;
    Ok(nanos / 1_000)
}

/// The edition of [`edition`] in a country of as many parcels in a 동, regions, facilities and stores as there are.
#[tokio::test]
async fn a_question_costs_no_more_than_its_answer() -> Result<()> {
    let id = |n: usize| format!("00000000-0000-5000-8000-1{n:011}");
    let number = |n: usize| format!("99999101001{n:08}");
    let filler = "가".repeat(1_000);
    let document = |n: usize| {
        let (place_id, pnu) = if n == 0 {
            (LAND.to_owned(), PNU.to_owned())
        } else {
            (id(n), number(n))
        };
        let numbers = json!([{ "pnu": pnu, "from": null, "until": null }]);
        let place = json!({
            "place_id": place_id, "status": "standing", "pnu": pnu, "numbers": numbers, "lon": 127.1235, "lat": 36.1235,
        });
        let sections = json!({ "place": place, "land_register": { "land_category": filler } });
        json!({ "key": format!("{BORN_IN}{place_id}"), "document": { "sections": sections } })
    };
    let to = |key: String, place_id: String| json!({ "key": key, "born_in": BORN_IN, "place_id": place_id });
    let parcels: Vec<Value> = (0..4_096).map(document).collect();
    let mut numbers: Vec<Value> = (1..4_096).map(|n| to(number(n), id(n))).collect();
    numbers.push(to(PNU.to_owned(), LAND.to_owned()));
    let mut ids: Vec<Value> = (1..4_096).map(|n| to(id(n), String::new())).collect();
    ids.extend([
        to(LAND.to_owned(), String::new()),
        to(MERGED.to_owned(), LAND.to_owned()),
    ]);
    let region = |n: usize| {
        let code = format!(
            "99{:03}{:03}{:02}",
            999 - n / 100 / 250,
            n / 100 % 250,
            n % 100
        );
        json!({ "key": code, "name": "다상동", "full_name": "가상도 나상시 다상동", "lat": 36.1235, "lon": 127.1235 })
    };
    let facility = |n: u32| {
        let lat = f64::from(n).mul_add(1e-5, 36.1235);
        json!({
            "key": "3", "kind": "school", "row_key": format!("{n:06}"), "name": "가상", "detail": "초등학교",
            "lat": lat, "lon": 127.1235,
        })
    };
    let store = |n: u32| {
        let lon = f64::from(n).mul_add(1e-5, 127.1235);
        json!({ "key": "7224", "lat": 36.1235, "lon": lon, "stores": 1 })
    };
    // As many as a 읍 has in twenty years, and a square with the most it lists.
    let first = NaiveDate::from_ymd_opt(2079, 1, 1).unwrap_or_default();
    let sale = |n: u32| {
        let day = (first + Days::new(u64::from(n) / 3)).to_string();
        land(&format!("99999100{:02}", n % 30), &day, n.into())
    };
    let cell = json!({
        "key": "1397706426", "answer": { "deals": { "amount_10k_krw": vec![123_456; 20_000] } },
    });
    let mut datasets = edition("대", "2026-12-30")?;
    datasets.extend([
        dataset(PARCEL, &parcels)?,
        dataset(PARCEL_NUMBER, &numbers)?,
        dataset(PARCEL_ID, &ids)?,
        dataset(REGION, &(0..20_000).map(region).collect::<Vec<_>>())?,
        dataset(FACILITY, &(0..15_000).map(facility).collect::<Vec<_>>())?,
        dataset(STORE, &(0..20_000).map(store).collect::<Vec<_>>())?,
        sold(&(0..20_000).map(sale).collect::<Vec<_>>())?,
        dataset(DEAL_CELL, &[cell])?,
    ]);
    let beside = Router::new()
        .route("/v1/deals", got(deals))
        .with_state(Arc::new(DealZones::open()?));
    let (_shelf, keeper, app) = opening_beside(datasets, beside).await?;
    keeper.look().await;
    let mut over = Vec::new();
    for (path, limit) in LIMITS {
        let before = spent()?;
        for _ in 0..TIMES {
            let (status, _, answer) = get(&app, path, None).await?;
            assert!(
                status == StatusCode::OK || status == StatusCode::SEE_OTHER,
                "{path}: {status} {answer}"
            );
        }
        let each = (spent()? - before) / TIMES;
        if each > limit {
            over.push((path, each, limit));
        }
    }
    assert!(
        over.is_empty(),
        "microseconds asked for, and allowed: {over:#?}"
    );
    Ok(())
}
