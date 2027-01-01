//! The rows of the deals' files (`deal`, `complex-deal`), a deal each, in the order of their keys. They are read twice:
//! every deal asked for with what the figures are worked out of, and what a list shows of those alone that are on it.

use std::cmp::Reverse;
use std::collections::HashMap;

use anyhow::{ensure, Context as _};
use arrow_array::types::{Float64Type, Int64Type};
use arrow_array::{Array as _, RecordBatch};
use chrono::{Datelike as _, NaiveDate};
use foundation_contracts::deals::{SoldDeal, SoldPart, ZoneGroup};
use foundation_serving_files::{
    read::Keys,
    shape::{texts, KEY},
};

use crate::{
    deals::Deal,
    serving::{column, numbers, Reading},
};

/// How many of the newest deals a list has when no year is asked for.
const RECENT: usize = 20;
/// The most deals of one year a list has.
const OF_A_YEAR: usize = 1_000;

/// What the figures are worked out of.
pub const FIGURES: [&str; 5] = [
    KEY,
    "zone",
    "sold",
    "price_10k_krw_per_m2",
    "price_10k_krw_per_building_m2",
];
/// What a list shows.
const SHOWN: [&str; 16] = [
    KEY,
    "code",
    "jibun_raw",
    "deal_amount_10k_krw",
    "land_area_m2",
    "building_area_m2",
    "building_type",
    "building_use",
    "land_use",
    "jimok",
    "build_year",
    "floor",
    "share_dealing_type",
    "sold",
    "price_10k_krw_per_m2",
    "price_basis",
];

/// A deal, and where its row lies.
#[derive(Debug)]
pub struct Row<'a> {
    /// The key of its row.
    pub key: &'a str,
    /// How many rows of that key lie before it.
    place: usize,
    /// What the figures take of it.
    pub deal: SoldDeal,
}

impl<'a> Row<'a> {
    /// Every row of `read`, which has the columns [`FIGURES`].
    ///
    /// # Errors
    /// It has not all of them, or a key tells no day.
    pub fn all(read: &'a [RecordBatch]) -> anyhow::Result<Vec<Self>> {
        let mut places = places(read)?.into_iter();
        let mut all = Vec::with_capacity(places.len());
        for rows in read {
            let (zones, sold) = (numbers::<Int64Type>(rows, "zone")?, texts(rows, "sold")?);
            let price = numbers::<Float64Type>(rows, "price_10k_krw_per_m2")?;
            let by_building = numbers::<Float64Type>(rows, "price_10k_krw_per_building_m2")?;
            for (at, (key, place)) in places.by_ref().take(rows.num_rows()).enumerate() {
                let deal = SoldDeal {
                    day: day_of(key)?,
                    zone: ZoneGroup::at(usize::try_from(zones.value(at))?),
                    sold: SoldPart::of(sold.value(at)),
                    price_10k_krw_per_m2: price.is_valid(at).then(|| price.value(at)),
                    price_10k_krw_per_building_m2: by_building
                        .is_valid(at)
                        .then(|| by_building.value(at)),
                };
                all.push(Self { key, place, deal });
            }
        }
        Ok(all)
    }
}

/// The key of each row, and how many rows of that key lie before it.
fn places(read: &[RecordBatch]) -> anyhow::Result<Vec<(&str, usize)>> {
    let mut places: Vec<(&str, usize)> = Vec::new();
    for key in column(read, KEY)? {
        let before = places.last().filter(|(last, _)| *last == key);
        places.push((key, before.map_or(0, |(_, place)| place + 1)));
    }
    Ok(places)
}

/// The day of the contract, which a key ends with.
fn day_of(key: &str) -> anyhow::Result<NaiveDate> {
    let digits = key.len().checked_sub(8).and_then(|start| key.get(start..));
    let day = digits.and_then(|digits| {
        let number: u32 = digits.parse().ok()?;
        let year = i32::try_from(number / 10_000).ok()?;
        NaiveDate::from_ymd_opt(year, number / 100 % 100, number % 100)
    });
    day.with_context(|| format!("{key} tells no day"))
}

/// Those of `rows` a list has: of `year` at most 1,000, or the newest 20. The newest come first, and those of one day as
/// they are.
pub fn listed<'a, 'b>(
    rows: impl IntoIterator<Item = &'b Row<'a>>,
    year: Option<i32>,
) -> Vec<&'b Row<'a>> {
    let of_year = |row: &&Row<'a>| year.is_none_or(|year| row.deal.day.year() == year);
    let mut listed: Vec<_> = rows.into_iter().filter(of_year).collect();
    listed.sort_by_key(|row| Reverse(row.deal.day));
    listed.truncate(year.map_or(RECENT, |_| OF_A_YEAR));
    listed
}

/// What a list shows of the deals `listed`, whose rows are of `dataset`, in their order.
///
/// # Errors
/// A file cannot be read, or has not the rows it had.
pub async fn shown(
    reading: &Reading,
    dataset: &str,
    listed: &[&Row<'_>],
) -> anyhow::Result<Vec<Deal>> {
    let wanted = listed.iter().map(|row| Keys::One(row.key.to_owned()));
    let read = reading.rows(dataset, wanted.collect(), &SHOWN).await?;
    let ranks = listed.iter().enumerate();
    let ranks: HashMap<_, _> = ranks
        .map(|(rank, row)| ((row.key, row.place), rank))
        .collect();
    let mut deals = Vec::with_capacity(listed.len());
    let mut places = places(&read)?.into_iter();
    for rows in &read {
        for (at, place) in places.by_ref().take(rows.num_rows()).enumerate() {
            if let Some(rank) = ranks.get(&place) {
                deals.push((*rank, deal(rows, at, place.0)?));
            }
        }
    }
    ensure!(
        deals.len() == listed.len(),
        "{dataset} has not every deal it was found to have"
    );
    deals.sort_by_key(|(rank, _)| *rank);
    Ok(deals.into_iter().map(|(_, deal)| deal).collect())
}

/// The deal of the row `at`, whose key is `key`.
fn deal(rows: &RecordBatch, at: usize, key: &str) -> anyhow::Result<Deal> {
    let text = |column: &str| -> anyhow::Result<Option<String>> {
        let column = texts(rows, column)?;
        Ok(column.is_valid(at).then(|| column.value(at).to_owned()))
    };
    let whole = |column: &str| -> anyhow::Result<Option<i64>> {
        let column = numbers::<Int64Type>(rows, column)?;
        Ok(column.is_valid(at).then(|| column.value(at)))
    };
    let number = |column: &str| -> anyhow::Result<Option<f64>> {
        let column = numbers::<Float64Type>(rows, column)?;
        Ok(column.is_valid(at).then(|| column.value(at)))
    };
    Ok(Deal {
        deal_date: day_of(key)?.to_string(),
        legal_dong_code: text("code")?.context("a deal without its 법정동")?,
        jibun_raw: text("jibun_raw")?,
        deal_amount_10k_krw: whole("deal_amount_10k_krw")?.context("a deal without its price")?,
        land_area_m2: number("land_area_m2")?,
        building_area_m2: number("building_area_m2")?,
        building_type: text("building_type")?,
        building_use: text("building_use")?,
        land_use: text("land_use")?,
        jimok: text("jimok")?,
        build_year: whole("build_year")?.map(i32::try_from).transpose()?,
        floor: text("floor")?,
        share_dealing_type: text("share_dealing_type")?,
        sold: SoldPart::of(&text("sold")?.unwrap_or_default()),
        price_10k_krw_per_m2: number("price_10k_krw_per_m2")?,
        price_basis: serde_json::from_value(text("price_basis")?.into())?,
    })
}
