//! The past land prices of the D150 shapefile: only its DBF is read, made the CSV the other lanes read.
//!
//! The provider files a large 시도 in parts (`AL_D150_41_20261110.dbf`, `…(2).dbf`, …) and names its columns
//! `A0`..`A19` alone, so a header check says little of what they mean: the release is held to the years it
//! shares with the one before it (`release_compare_stage::PastYears`).

use std::{fs, io::Write, path::Path};

use anyhow::{ensure, Context};
use lakehouse_domain::SILVER_LAND_PAST_OFFICIAL_PRICE;

use super::{run_lane, Lane, SeekableSource};

/// The DBF has no `.cpg`; its text is CP949, as the provider's other land files.
const DBF_ENCODING: &str = "cp949";

pub(super) const LAND_PAST_OFFICIAL_PRICE_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_PAST_OFFICIAL_PRICE",
    contract: &SILVER_LAND_PAST_OFFICIAL_PRICE,
    expected_header: &[
        "A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9", "A10", "A11", "A12", "A13",
        "A14", "A15", "A16", "A17", "A18", "A19",
    ],
    csv_columns: &[
        Some("pnu"),
        None,
        None,
        None,
        None,
        None,
        None,
        Some("base_year"),
        None,
        None, // A9, this year's price: silver.land_individual_price holds it.
        None,
        None,
        None,
        None,
        None,
        None,
        Some("price_per_m2_1_year_before"),
        Some("price_per_m2_2_years_before"),
        Some("price_per_m2_3_years_before"),
        Some("price_per_m2_4_years_before"),
    ],
    // The first part names the 시도 and the vintage; it brings the others.
    member_matches: |name| {
        name.starts_with("AL_D150_") && name.ends_with(".dbf") && !name.ends_with(").dbf")
    },
    pnu_position: Some(0),
    positive_area: false,
    delimiter: None,
};

/// Exports every parcel's price of the four past years through the shared handoff transport.
///
/// # Errors
/// Refuses another DBF layout, parts that are not 1, 2, …, and failed IO.
pub async fn run_land_past_official_price() -> anyhow::Result<()> {
    run_lane(&LAND_PAST_OFFICIAL_PRICE_LANE).await
}

/// Writes every part of the DBF `first` begins as one CSV: the column names, then a line per record
/// whose unmapped cells are empty. A mapped cell is a number, so none is quoted.
pub(super) fn dbf_as_csv(
    archive: &mut zip::ZipArchive<SeekableSource>,
    first: &str,
    lane: &Lane,
    csv: &Path,
) -> anyhow::Result<()> {
    let stem = first.trim_end_matches(".dbf");
    let mut parts = 0;
    for name in archive.file_names() {
        let name = name.context("failed to decode a ZIP member name")?;
        parts += usize::from(name.starts_with(stem) && name.ends_with(".dbf"));
    }
    let mut out = std::io::BufWriter::new(fs::File::create(csv).context("failed to make the CSV")?);
    writeln!(out, "{}", lane.expected_header.join(","))?;
    for part in 1..=parts {
        let name = if part == 1 {
            first.to_owned()
        } else {
            format!("{stem}({part}).dbf")
        };
        let member = archive
            .by_name(&name)
            .with_context(|| format!("the ZIP holds {parts} parts of {stem} and none is {name}"))?;
        foundation_shapefile::for_each_dbf_record(member, DBF_ENCODING, |record| {
            ensure!(
                record.len() == lane.expected_header.len(),
                "{name} has {} columns, not the layout this lane maps",
                record.len()
            );
            for (position, (column, mapped)) in lane
                .expected_header
                .iter()
                .zip(lane.csv_columns)
                .enumerate()
            {
                let cell = record.get(*column).with_context(|| {
                    format!("{name} has no column {column}: not the layout this lane maps")
                })?;
                if position > 0 {
                    out.write_all(b",")?;
                }
                if mapped.is_some() {
                    match cell {
                        serde_json::Value::Null => {}
                        serde_json::Value::String(text) => out.write_all(text.as_bytes())?,
                        number => write!(out, "{number}")?,
                    }
                }
            }
            out.write_all(b"\n")?;
            Ok(())
        })?;
    }
    out.flush().context("failed to write the CSV")
}
