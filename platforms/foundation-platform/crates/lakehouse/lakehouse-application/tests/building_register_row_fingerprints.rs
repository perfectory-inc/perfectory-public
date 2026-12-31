//! The four 건축물대장 plans write the same rows they wrote before: the digest of every row (or
//! refusal) of one set of synthetic lines, so shared code that changes a value, a key or its
//! order shows here.

use chrono::{DateTime, Utc};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use lakehouse_application::building_register_title_silver_plan as title;
use lakehouse_application::{
    build_building_register_floor_silver_handoff,
    building_register_unit_area_silver_part_row_to_jsonl,
    building_register_unit_area_silver_row_to_jsonl, building_register_unit_silver_row_to_jsonl,
    normalize_building_register_floor_silver_rows,
    normalize_building_register_unit_area_silver_rows,
    normalize_building_register_unit_silver_rows,
    parse_building_register_floor_source_row_from_hub_bulk_text_line,
    parse_building_register_unit_area_source_row_from_hub_bulk_text_line_via,
    parse_building_register_unit_source_row_from_hub_bulk_text_line_via,
    BuildingRegisterFloorSilverRowsInput, BuildingRegisterUnitAreaSilverRowsInput,
    BuildingRegisterUnitSilverRowsInput,
};
use sha2::{Digest, Sha256};

const KEY: &str = "bronze/source=synthetic/OPN20990920.zip";
const RELEASE: &str = "synthetic-20990920";
const LINES: u64 = 600;

/// What a field may hold: empties, spaces, codes, names, numbers and text a number is not.
const VALUES: [&str; 30] = [
    "",
    "1",
    "2",
    "0",
    "10",
    "20",
    "21",
    "30",
    " 지상 ",
    "지상",
    "지하",
    "옥탑",
    "각층",
    "4층",
    "지하2층",
    "전유",
    "공용",
    "주건축물",
    "부속건축물",
    "3.50",
    "0.0",
    "-1",
    "NaN",
    "inf",
    "1e3",
    "19710217",
    "20991301",
    "70000",
    "\"따옴표\"\\",
    "A동 101호",
];

/// Line `n` of a register of `columns` columns: every field picked by its line and column, the
/// parcel codes from the column `lot` on and mostly well-formed; now and then too few fields or no
/// key.
fn line(n: u64, columns: u64, lot: u64) -> String {
    let pick = |column: u64, of: usize| {
        let digest = Sha256::digest(format!("{n}:{column}").as_bytes());
        usize::from(u16::from_be_bytes([digest[0], digest[1]])) % of
    };
    let width = if n.is_multiple_of(97) {
        columns / 3
    } else {
        columns
    };
    (0..width)
        .map(|column| match column {
            0 if n.is_multiple_of(89) => " ".to_owned(),
            // A few lines share a key, as duplicate rows do.
            0 => format!(" {} ", 1_000_000 + n / 3),
            _ => match column.checked_sub(lot) {
                Some(0) => {
                    ["99999", "99998", "9999"][pick(column, 20).saturating_sub(17)].to_owned()
                }
                Some(1) => "00101".to_owned(),
                Some(2) => ["0", "1", "2"][pick(column, 20).saturating_sub(17)].to_owned(),
                Some(3) => format!("{:04}", pick(column, 10_000)),
                Some(4) => ["0000", "0007", "12", ""][pick(column, 4)].to_owned(),
                _ => VALUES[pick(column, VALUES.len())].to_owned(),
            },
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn stamps() -> anyhow::Result<(DateTime<Utc>, DateTime<Utc>)> {
    Ok((
        "2099-09-01T00:00:00Z".parse()?,
        "2099-09-20T01:02:03.456789Z".parse()?,
    ))
}

/// The digest of `rows` in their order, with how many of them are rows rather than refusals.
fn fingerprint(rows: &[Result<String, String>]) -> String {
    let mut digest = Sha256::new();
    for row in rows {
        match row {
            Ok(row) => digest.update(format!("row {row}\n")),
            Err(refusal) => digest.update(format!("refused {refusal}\n")),
        }
    }
    format!(
        "{} rows, {} refusals, {:x}",
        rows.iter().filter(|row| row.is_ok()).count(),
        rows.iter().filter(|row| row.is_err()).count(),
        digest.finalize()
    )
}

/// The lines parsed: the rows to normalize together, and each refusal in its line's place.
fn parsed<R, E: std::fmt::Display>(
    columns: u64,
    lot: u64,
    parse: impl Fn(&str, &str, u64) -> Result<R, E>,
) -> (Vec<R>, Vec<Result<String, String>>) {
    let mut records = Vec::new();
    let mut refusals = Vec::new();
    for n in 1..=LINES {
        match parse(&line(n, columns, lot), KEY, n) {
            Ok(record) => records.push(record),
            Err(error) => refusals.push(Err(error.to_string())),
        }
    }
    let first = line(1, columns, lot);
    for refused in [parse(&first, " ", 1), parse(&first, KEY, 0)] {
        refusals.push(match refused {
            Ok(_) => Ok("accepted".to_owned()),
            Err(error) => Err(error.to_string()),
        });
    }
    (records, refusals)
}

/// The rows `normalize` makes of all `records` together; when one of them refuses them all, that
/// refusal and then what it makes of each alone.
fn normalized<R, T, E: std::fmt::Display>(
    records: &[R],
    normalize: impl Fn(&[R]) -> Result<Vec<T>, E>,
) -> Vec<Result<T, String>> {
    match normalize(records) {
        Ok(rows) => rows.into_iter().map(Ok).collect(),
        Err(refusal) => std::iter::once(Err(refusal.to_string()))
            .chain(records.chunks(1).flat_map(|one| match normalize(one) {
                Ok(rows) => rows.into_iter().map(Ok).collect(),
                Err(refusal) => vec![Err(refusal.to_string())],
            }))
            .collect(),
    }
}

fn unit() -> anyhow::Result<String> {
    let crosswalk = SigunguCrosswalk::identity();
    let (records, mut out) = parsed(27, 8, |line, key, n| {
        parse_building_register_unit_source_row_from_hub_bulk_text_line_via(
            &crosswalk, line, key, n,
        )
    });
    let (valid_from_utc, ingested_at_utc) = stamps()?;
    for row in normalized(&records, |records| {
        normalize_building_register_unit_silver_rows(&BuildingRegisterUnitSilverRowsInput {
            records,
            source_snapshot_id: RELEASE,
            bronze_object_key: KEY,
            valid_from_utc,
            ingested_at_utc,
        })
    }) {
        out.push(match row {
            Ok(row) => Ok(building_register_unit_silver_row_to_jsonl(&row)?),
            Err(refusal) => Err(refusal),
        });
    }
    Ok(fingerprint(&out))
}

fn unit_area() -> anyhow::Result<String> {
    let crosswalk = SigunguCrosswalk::identity();
    let (records, mut out) = parsed(39, 8, |line, key, n| {
        parse_building_register_unit_area_source_row_from_hub_bulk_text_line_via(
            &crosswalk, line, key, n,
        )
    });
    let (valid_from_utc, ingested_at_utc) = stamps()?;
    for row in normalized(&records, |records| {
        normalize_building_register_unit_area_silver_rows(
            &BuildingRegisterUnitAreaSilverRowsInput {
                records,
                source_snapshot_id: RELEASE,
                bronze_object_key: KEY,
                valid_from_utc,
                ingested_at_utc,
            },
        )
    }) {
        let row = match row {
            Ok(row) => row,
            Err(refusal) => {
                out.push(Err(refusal));
                continue;
            }
        };
        out.push(Ok(building_register_unit_area_silver_row_to_jsonl(&row)?));
        out.push(Ok(building_register_unit_area_silver_part_row_to_jsonl(
            &row, "part-1",
        )?));
    }
    Ok(fingerprint(&out))
}

fn title() -> anyhow::Result<String> {
    let crosswalk = SigunguCrosswalk::identity();
    let (records, mut out) = parsed(77, 8, |line, key, n| {
        title::parse_building_register_title_source_row_from_hub_bulk_text_line_via(
            &crosswalk, line, key, n,
        )
    });
    let (valid_from_utc, ingested_at_utc) = stamps()?;
    for row in normalized(&records, |records| {
        title::normalize_building_register_title_silver_rows(
            &title::BuildingRegisterTitleSilverRowsInput {
                records,
                source_snapshot_id: RELEASE,
                bronze_object_key: KEY,
                valid_from_utc,
                ingested_at_utc,
            },
        )
    }) {
        out.push(match row {
            Ok(row) => Ok(title::building_register_title_silver_row_to_jsonl(&row)?),
            Err(refusal) => Err(refusal),
        });
    }
    Ok(fingerprint(&out))
}

fn floor() -> anyhow::Result<String> {
    let crosswalk = SigunguCrosswalk::identity();
    let (records, mut out) = parsed(33, 4, |line, key, n| {
        parse_building_register_floor_source_row_from_hub_bulk_text_line(&crosswalk, line, key, n)
    });
    let (valid_from_utc, ingested_at_utc) = stamps()?;
    let mut rows = Vec::new();
    for row in normalized(&records, |records| {
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records,
            source_snapshot_id: RELEASE,
            bronze_object_key: KEY,
            valid_from_utc,
            ingested_at_utc,
        })
    }) {
        match row {
            Ok(row) => rows.push(row),
            Err(refusal) => out.push(Err(refusal)),
        }
    }
    let handoff = build_building_register_floor_silver_handoff(&rows)?;
    out.extend(handoff.jsonl.lines().map(|line| Ok(line.to_owned())));
    out.push(Ok(format!("{:?}", handoff.quality_metrics)));
    Ok(fingerprint(&out))
}

#[test]
fn the_registers_write_the_rows_they_wrote() -> anyhow::Result<()> {
    assert_eq!(
        [
            ("unit", unit()?),
            ("unit area", unit_area()?),
            ("title", title()?),
            ("floor", floor()?),
        ],
        [
            ("unit", "588 rows, 14 refusals, 50770ef10b0c9ca9067bbac7ee7e5b9f5b979f9ecc2c4265637b953359aefa67".to_owned()),
            ("unit area", "1176 rows, 14 refusals, f337c8814e5bc3ccfbb48e68d0e8c85cc52ba6a912ae2fcce456afc367b0a677".to_owned()),
            ("title", "588 rows, 14 refusals, 166b40c9b9d3ef5175ca16f6356d42bd7beed6f478051f2909e6f44d14ab69e4".to_owned()),
            ("floor", "589 rows, 14 refusals, 84e689d4e6539020962d26813dd19ae16edb463232f5b263b0cd2014fc38a99e".to_owned()),
        ]
    );
    Ok(())
}
