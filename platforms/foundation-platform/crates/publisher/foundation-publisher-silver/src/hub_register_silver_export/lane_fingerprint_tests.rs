//! Every lane named in code writes the rows it wrote before its table and its export became one row
//! of a list: the row count and the digest of every row of one set of synthetic lines.

use super::*;
use crate::hub_register_lanes as lanes;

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

/// Measured on the code before the lanes became a list.
const WRITTEN: &str = "\
ENERGY_ELECTRICITY 48 ea402e7ce9d2eb8e597eb55f27961fa6f3e86286dbdaa4a6e134cbf6168dd85d
ENERGY_GAS 48 dc2119df4e714354f1036682373d4106d9c34ac3f655c170e1b115918cffe591
MAINTENANCE_REGULAR_INSPECTION 48 03501d52a18e4ae020e4ae154bb18eaf7fe3e7ce1428f574d764a4da50a582bb
PERMIT_ANNEX_PARKING 48 d1fb9ab6eea80f1c7895fff21b43cbb28b61ac7e3068655eac691d838535ba7c
PERMIT_BASIS 48 62d76f4ce9e1dc91b45ec6d29030cbbc6c1b4b9b39a042ee287ca5511f6b806b
PERMIT_BUILDING_OUTLINE 48 baa7e0bf62d5d6cc9aa1b85f38861914f106db1a02a52ae3e72e7a2873626962
PERMIT_DEMOLITION_LOSS 48 06070ebabcc992699dc237ffe58a38d70d0876dba95416ecefd546725ae7df30
PERMIT_FLOOR_OVERVIEW 48 c64701082e8ad93e16274635f76fa6239497b8109a388f967602edb1e2fa5b34
PERMIT_MAJOR_REPAIR 48 d89a3ab95c6d86418212ff3fb591d3da665ad6f7238f4271b0baa7d0fd9e020b
PERMIT_PARKING 48 bbb7812f26333df6ad72ec294de9d6e5d011cb52b5105610089d003aa588cf6c
PERMIT_SITE_LOCATION 48 5aab130bbb06eb55029ba3863b7ed145c3b9c4c592e3f316cb4724469cf07bda
PERMIT_STRUCTURE_LEDGER 48 e4668405e3f45b384ac1be7b84a4083370781acc18d1499f0792613cde2f157c
PERMIT_TEMPORARY_BUILDING 48 afcedf1f53831b533d5e1d257cbac2e3dcefaac9d8b1aa8c68f7ea2615c426b7
APARTMENT_PRICE 48 7e5a20f8d787cc9910427e556c61f2eafb3b657a4f478801a657dead91f2bce6
EXCLUSIVE_UNIT 48 37ae818e2a23c64a02668a066e552037eca4b4fdcbf780a52774e367e7a859cd
REGISTER_MASTER 48 8a61564b6161045e5fa2fbddd53df5f74261acdeecba6fc4e42be07353da2d00
REGISTER_SUB_PARCEL 48 602bc60b637eb4e3d69b50d55396e91b6c334307361945864d819f69259ac3a0
HOUSING_PERMIT_BASIS_OUTLINE 48 91ccecb501fd4dc671f4d841d1259d8f1402d8d5f1d0dbca83ceca048bd64103";
