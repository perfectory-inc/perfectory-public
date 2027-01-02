use lakehouse_domain::FolderLane;

use super::*;

#[test]
fn what_a_folder_s_lane_makes_hangs_on_no_order_of_the_lines() -> anyhow::Result<()> {
    hangs_on_no_order_of_the_lines(|lane| lane.run_by.is_none())
}

#[test]
fn what_a_run_of_several_makes_hangs_on_no_order_of_the_lines() -> anyhow::Result<()> {
    hangs_on_no_order_of_the_lines(|lane| lane.run_by.is_some())
}

/// Every such dataset folder's lane of a building HUB file, a new one too: its lines name four rows twice by the same key.
fn hangs_on_no_order_of_the_lines(such: fn(&FolderLane) -> bool) -> anyhow::Result<()> {
    let of_hub = lakehouse_domain::FOLDER_LANES.iter();
    for lane in of_hub.filter(|lane| lane.header.is_empty() && such(lane)) {
        let layout = || crate::hub_family_silver_export::folder_layout(lane);
        let read = layout()?;
        let at: BTreeMap<usize, &str> = read
            .columns
            .iter()
            .map(|(name, column)| (column.index, name.as_str()))
            .collect();
        let lines = crate::line_order::lines(read.column_count, "|", |row, position| {
            let written = match at.get(&position).copied() {
                Some("sigungu_cd") => "99999",
                Some("bjdong_cd") => "00101",
                Some("san_gubun") => "0",
                Some("bonbeon") => "0012",
                Some("bubeon") => "0003",
                _ if read.identity.contains(&position) => return (row % 8).to_string(),
                _ => return (row % 5 + position).to_string(),
            };
            written.to_owned()
        });
        let member = read.inner_file.replace("{YYYYMM}", "209908");
        crate::line_order::hangs_on_none(lane.id, &lines, |text| {
            let zip = test_support::fixture_named(text, &member)?;
            let report = test_support::convert_fixture(zip, layout()?, 5)?;
            let rows = report["decoded_rows"].as_array().context("its rows")?;
            let counted = json!([
                report["rows_emitted"],
                report["pnu_ok"],
                report["rejected_row_reasons"]
            ]);
            Ok((rows.clone(), counted))
        })?;
    }
    Ok(())
}
