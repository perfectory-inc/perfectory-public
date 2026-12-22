//! Every lane named in code writes the rows it wrote before its table and its export became one row
//! of a list: the row count and the digest of every row of one set of synthetic lines.

use super::*;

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
        (
            "ENERGY_ELECTRICITY",
            crate::building_energy_monthly_silver_export::electricity_layout()?,
        ),
        (
            "ENERGY_GAS",
            crate::building_energy_monthly_silver_export::gas_layout()?,
        ),
        (
            "MAINTENANCE_REGULAR_INSPECTION",
            crate::building_maintenance_regular_inspection_history_silver_export::layout()?,
        ),
        (
            "PERMIT_ANNEX_PARKING",
            crate::building_permit_annex_parking_silver_export::layout()?,
        ),
        (
            "PERMIT_BASIS",
            crate::building_permit_basis_outline_silver_export::layout()?,
        ),
        (
            "PERMIT_BUILDING_OUTLINE",
            crate::building_permit_building_outline_silver_export::layout()?,
        ),
        (
            "PERMIT_DEMOLITION_LOSS",
            crate::building_permit_demolition_loss_silver_export::layout()?,
        ),
        (
            "PERMIT_FLOOR_OVERVIEW",
            crate::building_permit_floor_overview_silver_export::layout()?,
        ),
        (
            "PERMIT_MAJOR_REPAIR",
            crate::building_permit_major_repair_silver_export::layout()?,
        ),
        (
            "PERMIT_PARKING",
            crate::building_permit_parking_silver_export::layout()?,
        ),
        (
            "PERMIT_SITE_LOCATION",
            crate::building_permit_site_location_silver_export::layout()?,
        ),
        (
            "PERMIT_STRUCTURE_LEDGER",
            crate::building_permit_structure_ledger_silver_export::layout()?,
        ),
        (
            "PERMIT_TEMPORARY_BUILDING",
            crate::building_permit_temporary_building_silver_export::layout()?,
        ),
        (
            "APARTMENT_PRICE",
            crate::building_register_apartment_price_silver_export::layout()?,
        ),
        (
            "EXCLUSIVE_UNIT",
            crate::building_register_exclusive_unit_silver_export::layout()?,
        ),
        (
            "REGISTER_MASTER",
            crate::building_register_master_silver_export::layout()?,
        ),
        (
            "REGISTER_SUB_PARCEL",
            crate::building_register_sub_parcel_silver_export::layout()?,
        ),
        (
            "HOUSING_PERMIT_BASIS_OUTLINE",
            crate::housing_permit_basis_outline_silver_export::layout()?,
        ),
    ]
    .into_iter()
    .map(|(name, layout)| Ok(format!("{name} {}", digest(layout)?)))
    .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(written.join("\n"), WRITTEN);
    Ok(())
}

/// Measured on the code before the lanes became a list.
const WRITTEN: &str = "\
not measured";
