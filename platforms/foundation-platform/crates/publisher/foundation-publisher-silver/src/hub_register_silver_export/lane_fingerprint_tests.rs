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
        std::iter::once(PRIMARY_PNU).chain(layout.extra_pnus.values().map(layout::PnuInputs::names))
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
        ("PERMIT_PARKING", lanes::PERMIT_PARKING.layout()?),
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
        ("EXCLUSIVE_UNIT", lanes::EXCLUSIVE_UNIT.layout()?),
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

/// How many rows each of three loads leaves to append to a lane's table: a month's file, the same file again, and the next
/// month's, which differs from it only in the columns no lane reads.
fn appended(layout: &Layout, contract: &str) -> anyhow::Result<[usize; 3]> {
    let refresh: Value = serde_json::from_str::<Value>(contract)?["silver_refresh"].take();
    let table = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        refresh["table"].as_str().context("the lane's table")?,
    )
    .context("a table with a contract")?;
    let content: Vec<String> =
        serde_json::from_value(refresh["compare"]["content_columns"].clone())?;
    let rule = CompareRule::of(table, &content)?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let mut appended = [0; 3];
    for (load, (edition, unread)) in [
        ("209908", None),
        ("209908", None),
        ("209909", Some("다른 값")),
    ]
    .into_iter()
    .enumerate()
    {
        let text: String = (0..LINES)
            .map(|n| {
                let line = line(layout, n);
                let mut fields: Vec<&str> = line.split('|').collect();
                for (index, field) in fields.iter_mut().enumerate() {
                    if layout.unused.iter().any(|(at, _)| *at == index) {
                        *field = unread.unwrap_or(field);
                    }
                }
                fields.join("|") + "\n"
            })
            .collect();
        let zip =
            test_support::fixture_named(&text, &layout.inner_file.replace("{YYYYMM}", "209908"))?;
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
        appended[load] = usize::try_from(stage.connection().query_row(
            "SELECT count(*) FROM changes",
            [],
            |row| row.get::<_, i64>(0),
        )?)?;
    }
    Ok(appended)
}

/// The second load and the third append nothing, except that a lane whose key is the row's own text takes a row of the
/// third for another.
fn appends_only_what_it_reads(layout: &Layout, contract: &str) -> anyhow::Result<()> {
    let [first, again, unread] =
        appended(layout, contract).with_context(|| layout.source.clone())?;
    assert!(
        first > 40 && again == 0,
        "{}: {first}, then {again}",
        layout.source
    );
    let by_text = layout.row_key == Some(layout::RowKey::Sha256OfRow);
    assert_eq!(unread > 0, by_text, "{}: {unread}", layout.source);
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

/// Measured on the code before the lanes became a list, whose rows also held the line's text.
const WRITTEN: &str = "\
ENERGY_ELECTRICITY 48 b3f7c1375ad1948e750a05fbd540901286ac9e2aed5407d36a57f4c3f4187ac5
ENERGY_GAS 48 183c7331ef744d4811984ac314deaec25f37b1dc26927fc1b37d1f2b11684122
MAINTENANCE_REGULAR_INSPECTION 48 06765598e3e7ef804a67c88a71cc71796fce3502d21ff1a34efc32a8100ab8de
PERMIT_ANNEX_PARKING 48 94dfd5f4478e27a8cf9c165744a0791aa6da001b331f85a11aa6e4ea6c3d2440
PERMIT_BASIS 48 4842e5acfdf65a9b1610ac5b1f7cdc8168a8349ff5de80515ac2219950c99297
PERMIT_BUILDING_OUTLINE 48 dd25558eec0e484bf5b1c7549d5dd46831e39ae8dd5bb1f2e040dec39864ac09
PERMIT_DEMOLITION_LOSS 48 a74a6721d2a95861c82866918e594d2703f728f40ba516572a4c8a93a482665e
PERMIT_FLOOR_OVERVIEW 48 0d1214981bd2e28497275a2d21b4d136d680673cf66cfefed531629dfb7a23ff
PERMIT_MAJOR_REPAIR 48 d7eb2f137453c890eb0491ad26addd15f447132c93105110c190b94975f8688a
PERMIT_PARKING 48 367bef4b5f2abdb5c6979d0fd485508200db9329f6b41780af8ecb03b4bf1fcf
PERMIT_SITE_LOCATION 48 2d4ebf0390071b96a31f6f6af14c10e5423282953bb39fd2cc0c5568c696f26e
PERMIT_STRUCTURE_LEDGER 48 c1893b7f68c264b272cbc6b3301aecf2eb10f2e25d848250a8af3bdf30ef3ff4
PERMIT_TEMPORARY_BUILDING 48 9f154110d26ba0cbc1935052e75267ac406729d5dcfe6c37f6774746e165af91
APARTMENT_PRICE 48 5ff185737061d449b404fc72a34ae9ef19ae33257b02cf6a8073033a75fa0697
EXCLUSIVE_UNIT 48 fef988b8efcf15f4302507814ad6963cab0cfe3f7ef3fc6dc46c8b19eabc92a4
REGISTER_MASTER 48 f0ce9f1661352d57f1fa4283c71ddd7f84510ae6835e4a7d82115762578954a1
REGISTER_SUB_PARCEL 48 8f26eaf28365f57ec3b76f3d0bace60b409a8b3486b3fda0e066282697561d46
HOUSING_PERMIT_BASIS_OUTLINE 48 fa696277c4253a5f6da4c5c63c2bf1000874bfcb74a823058363c256ca21d970";
