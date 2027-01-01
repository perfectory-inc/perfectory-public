//! Every lane named in code writes the rows it wrote before its table and its export became one row
//! of a list: the row count and the digest of every row of one set of synthetic lines.

use std::io::Write as _;

use super::*;
use crate::{
    hub_register_lanes as lanes,
    release_compare_stage::{compare_bucket, json_lines_relation, CompareRule, Stamp},
};

const LINES: usize = 50;

/// What a field that is no part of a PNU may hold.
const VALUES: [&str; 12] = [
    "",
    "0",
    "1",
    " 2 ",
    "12.50",
    "-1",
    "1e3",
    "20991301",
    "가상 이름",
    "\"따옴표\"",
    "\\",
    "A동 101호",
];

/// Line `n` of the lane: its PNU parts mostly well formed, every other field picked by line and column.
fn line(layout: &Layout, n: usize) -> String {
    let pick = |column: usize, of: usize| {
        let digest = sha2::Sha256::digest(format!("{n}:{column}").as_bytes());
        usize::from(u16::from_be_bytes([digest[0], digest[1]])) % of
    };
    let mut fields: Vec<String> = (0..layout.column_count)
        .map(|column| VALUES[pick(column, VALUES.len())].to_owned())
        .collect();
    for names in
        std::iter::once(layout::LOT).chain(layout.extra_pnus.values().map(layout::PnuInputs::names))
    {
        let parts = [
            ["99999", "99999", "99998", "99000"][pick(300, 4)].to_owned(),
            "00101".to_owned(),
            ["0", "0", "1", "2"][pick(301, 4)].to_owned(),
            pick(302, 9_999).to_string(),
            format!("{:04}", pick(303, 40)),
        ];
        for (name, part) in names.iter().zip(parts) {
            if let Some(column) = layout.columns.get(*name) {
                fields[column.index] = part;
            }
        }
    }
    // Two lines are cut short; the first never is, since the export refuses the file then.
    if n % 20 == 19 {
        fields.truncate(layout.column_count / 2);
    }
    fields.join("|")
}

fn digest(layout: Layout) -> anyhow::Result<String> {
    let text: String = (0..LINES).map(|n| line(&layout, n) + "\n").collect();
    let member = layout.inner_file.replace("{YYYYMM}", "209908");
    let zip = test_support::fixture_named(&text, &member)?;
    let mut report = test_support::convert_fixture(zip, layout, 16)?;
    let mut rows = report["decoded_rows"].take();
    for row in rows.as_array_mut().context("rows")? {
        let row = row.as_object_mut().context("row")?;
        // The two values that differ on every run: the clock and the attempt's key.
        row.remove("ingested_at_utc");
        row.remove("source_part_id");
    }
    let hash = sha2::Sha256::digest(serde_json::to_vec(&json!([
        rows,
        report["rejected_row_reasons"],
        report["joined_lines"],
        report["pnu_ok"],
        report["extra_pnu_ok"],
    ]))?);
    Ok(format!("{} {hash:x}", report["rows_emitted"]))
}

#[test]
fn every_lane_writes_the_rows_it_wrote() -> anyhow::Result<()> {
    let written = [
        ("ENERGY_ELECTRICITY", lanes::ENERGY_ELECTRICITY.layout()?),
        ("ENERGY_GAS", lanes::ENERGY_GAS.layout()?),
        (
            "MAINTENANCE_REGULAR_INSPECTION",
            lanes::MAINTENANCE_REGULAR_INSPECTION.layout()?,
        ),
        (
            "PERMIT_ANNEX_PARKING",
            lanes::PERMIT_ANNEX_PARKING.layout()?,
        ),
        ("PERMIT_BASIS", lanes::PERMIT_BASIS.layout()?),
        (
            "PERMIT_BUILDING_OUTLINE",
            lanes::PERMIT_BUILDING_OUTLINE.layout()?,
        ),
        (
            "PERMIT_DEMOLITION_LOSS",
            lanes::PERMIT_DEMOLITION_LOSS.layout()?,
        ),
        (
            "PERMIT_FLOOR_OVERVIEW",
            lanes::PERMIT_FLOOR_OVERVIEW.layout()?,
        ),
        ("PERMIT_MAJOR_REPAIR", lanes::PERMIT_MAJOR_REPAIR.layout()?),
        (
            "PERMIT_PARKING",
            crate::hub_family_silver_export::folder_layout_of("building-permit-parking")?,
        ),
        (
            "PERMIT_SITE_LOCATION",
            lanes::PERMIT_SITE_LOCATION.layout()?,
        ),
        (
            "PERMIT_STRUCTURE_LEDGER",
            lanes::PERMIT_STRUCTURE_LEDGER.layout()?,
        ),
        (
            "PERMIT_TEMPORARY_BUILDING",
            lanes::PERMIT_TEMPORARY_BUILDING.layout()?,
        ),
        ("APARTMENT_PRICE", lanes::APARTMENT_PRICE.layout()?),
        ("REGISTER_MASTER", lanes::REGISTER_MASTER.layout()?),
        ("REGISTER_SUB_PARCEL", lanes::REGISTER_SUB_PARCEL.layout()?),
        (
            "HOUSING_PERMIT_BASIS_OUTLINE",
            lanes::HOUSING_PERMIT_BASIS_OUTLINE.layout()?,
        ),
    ]
    .into_iter()
    .map(|(name, layout)| Ok(format!("{name} {}", digest(layout)?)))
    .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(written.join("\n"), WRITTEN);
    Ok(())
}

/// `line` with every column its lane does not read holding `value`.
fn unread(layout: &Layout, line: &str, value: &str) -> String {
    line.split('|')
        .enumerate()
        .map(|(index, field)| {
            if layout.unused.iter().any(|(at, _)| *at == index) {
                value
            } else {
                field
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Loads files of `(vintage, lines)` into a lane's table one after another: the rows each appends, and the rows current
/// after it.
fn loaded(
    layout: &Layout,
    contract: &str,
    files: &[(&str, Vec<String>)],
) -> anyhow::Result<Vec<[usize; 2]>> {
    let refresh: Value = serde_json::from_str::<Value>(contract)?["silver_refresh"].take();
    let table = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        refresh["table"].as_str().context("the lane's table")?,
    )
    .context("a table with a contract")?;
    let rule = CompareRule::of(table)?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let mut left = Vec::new();
    for (load, (edition, lines)) in files.iter().enumerate() {
        let zip = test_support::fixture_named(
            &lines.join("\n"),
            &layout.inner_file.replace("{YYYYMM}", "209908"),
        )?;
        let report = test_support::convert_fixture(zip, layout.clone(), 1_000)?;
        let rows = report["decoded_rows"].as_array().context("rows")?;
        let handoff = stage.directory().join(format!("{load}.jsonl"));
        let mut lines = std::fs::File::create(&handoff)?;
        for row in rows {
            writeln!(lines, "{row}")?;
        }
        let release = json_lines_relation(table, &[sql_path(&handoff)?])?;
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TABLE release_rows AS {release}; \
             CREATE TABLE IF NOT EXISTS main_rows AS FROM release_rows LIMIT 0"
        ))?;
        compare_bucket(
            &stage,
            table,
            &rule,
            "release_rows",
            "main_rows",
            "TRUE",
            Stamp {
                source_snapshot_id: edition,
                edition: Some(edition),
                run_at: chrono::DateTime::from_timestamp(4_071_000_000 + i64::try_from(load)?, 0)
                    .context("an instant")?,
            },
        )?;
        stage.connection().execute_batch(
            "CREATE OR REPLACE TABLE changes AS FROM rc_changes; \
             INSERT INTO main_rows FROM changes",
        )?;
        let current = table
            .current_rows_sql_template()
            .context("a table of current rows")?
            .replace(lakehouse_domain::CURRENT_ROWS_COLUMNS, "*")
            .replace(lakehouse_domain::CURRENT_ROWS_SOURCE, "main_rows")
            .replace(lakehouse_domain::CURRENT_ROWS_FILTER, "TRUE");
        left.push(stage.connection().query_row(
            &format!("SELECT (SELECT count(*) FROM changes), count(*) FROM ({current})"),
            [],
            |row| Ok([row.get::<_, usize>(0)?, row.get::<_, usize>(1)?]),
        )?);
    }
    Ok(left)
}

/// A release loaded again, or changed only in the columns no lane reads, appends nothing. Rows the lane reads alike are as
/// many as the file holds, and when one of them leaves, the rows of their key are written again.
fn appends_only_what_it_reads(layout: &Layout, contract: &str) -> anyhow::Result<()> {
    let lines: Vec<String> = (0..LINES).map(|n| line(layout, n)).collect();
    let other = lines.iter().map(|line| unread(layout, line, "다른 값"));
    let left = loaded(
        layout,
        contract,
        &[
            ("209908", lines.clone()),
            ("209908", lines.clone()),
            ("209909", other.collect()),
        ],
    )
    .with_context(|| layout.source.clone())?;
    let rows = left[0][0];
    assert!(rows > 40, "{}: {rows}", layout.source);
    assert_eq!(left, [[rows; 2], [0, rows], [0, rows]], "{}", layout.source);
    let one = &lines[0];
    let alike = [one.clone(), one.clone(), unread(layout, one, "다른 값")];
    let left = loaded(
        layout,
        contract,
        &[("209908", alike.to_vec()), ("209909", alike[1..].to_vec())],
    )
    .with_context(|| layout.source.clone())?;
    assert_eq!(left, [[3, 3], [2, 2]], "{}", layout.source);
    Ok(())
}

#[test]
fn a_release_loaded_again_appends_nothing_to_a_lane_named_in_code() -> anyhow::Result<()> {
    for lane in lanes::ALL {
        appends_only_what_it_reads(&lane.layout()?, lane.contract)?;
    }
    Ok(())
}

#[test]
fn a_release_loaded_again_appends_nothing_to_a_lane_of_a_family() -> anyhow::Result<()> {
    for lane in lakehouse_domain::hub_family_lanes() {
        let layout = crate::hub_family_silver_export::layout(lane)?;
        appends_only_what_it_reads(&layout, lane.source_document)?;
    }
    Ok(())
}

#[test]
fn a_release_loaded_again_appends_nothing_to_a_lane_of_a_folder() -> anyhow::Result<()> {
    let lanes = lakehouse_domain::FOLDER_LANES.iter();
    for lane in lanes.filter(|lane| lane.header.is_empty()) {
        let layout = crate::hub_family_silver_export::folder_layout(lane)?;
        appends_only_what_it_reads(&layout, lane.source_document)?;
    }
    Ok(())
}

/// Measured on the code before the lanes became a list; of the lanes whose key was made of the row, on the rows without it.
const WRITTEN: &str = "\
ENERGY_ELECTRICITY 48 390e821d353cd74f1e0ae1f36577ce2742d869f7a9515231cdb47bc1589282e9
ENERGY_GAS 48 8be623564f793f69d37e01bf10ce79925ebc19acc967e46b069cbb05511ca188
MAINTENANCE_REGULAR_INSPECTION 48 b358272ff6224cc3905897ce9c44ee3bd53e1950bf50dc30d907c0fd31ce42b9
PERMIT_ANNEX_PARKING 48 0f416001686efbc0c9750fc843ddb90010b073d9311d9e6d7d6812c6411117de
PERMIT_BASIS 48 4842e5acfdf65a9b1610ac5b1f7cdc8168a8349ff5de80515ac2219950c99297
PERMIT_BUILDING_OUTLINE 48 dd25558eec0e484bf5b1c7549d5dd46831e39ae8dd5bb1f2e040dec39864ac09
PERMIT_DEMOLITION_LOSS 48 bb19ee152c4ada928a37ade60e52af1e4956014c0201c5b74ef23f716600ecd0
PERMIT_FLOOR_OVERVIEW 48 0d1214981bd2e28497275a2d21b4d136d680673cf66cfefed531629dfb7a23ff
PERMIT_MAJOR_REPAIR 48 9513498facd565be22f1168dfcc5c529ad370c7a772e65c36ca8ac7959127ba6
PERMIT_PARKING 48 367bef4b5f2abdb5c6979d0fd485508200db9329f6b41780af8ecb03b4bf1fcf
PERMIT_SITE_LOCATION 48 2d4ebf0390071b96a31f6f6af14c10e5423282953bb39fd2cc0c5568c696f26e
PERMIT_STRUCTURE_LEDGER 48 ad9129cea6cade54c7a457a9f872fceabc8073aac905587aa3022b1426111227
PERMIT_TEMPORARY_BUILDING 48 92d621fc348fe92680c2f8fcd8ca12071305cdfd93b8c87090cec8655f761f91
APARTMENT_PRICE 48 5ff185737061d449b404fc72a34ae9ef19ae33257b02cf6a8073033a75fa0697
REGISTER_MASTER 48 f0ce9f1661352d57f1fa4283c71ddd7f84510ae6835e4a7d82115762578954a1
REGISTER_SUB_PARCEL 48 8f26eaf28365f57ec3b76f3d0bace60b409a8b3486b3fda0e066282697561d46
HOUSING_PERMIT_BASIS_OUTLINE 48 fa696277c4253a5f6da4c5c63c2bf1000874bfcb74a823058363c256ca21d970";
