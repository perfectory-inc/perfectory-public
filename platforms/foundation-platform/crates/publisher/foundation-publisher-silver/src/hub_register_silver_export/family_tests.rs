//! Every HUB lane that composes a PNU, converted from rows its own contract describes: a lane is
//! tested by being listed, not by a file of its own.

use super::*;

/// A synthetic row of `layout`: each named column holds its own name and the 지번 a synthetic lot.
fn row(layout: &Layout, san: &str) -> String {
    let mut fields = vec![String::new(); layout.column_count];
    for (name, column) in &layout.columns {
        fields[column.index] = format!("v-{name}");
    }
    for (name, value) in [
        ("sigungu_cd", "99999"),
        ("bjdong_cd", "00101"),
        ("san_gubun", san),
        ("bonbeon", "0012"),
        ("bubeon", "0003"),
    ] {
        if let Some(column) = layout.columns.get(name) {
            fields[column.index] = value.to_owned();
        }
    }
    fields.join("|")
}

fn convert_text(layout: &Layout, text: &str) -> anyhow::Result<Value> {
    let member = layout.inner_file.replace("{YYYYMM}", "209908");
    let zip = test_support::fixture_named(text, &member)?;
    test_support::convert_fixture(zip, layout.clone(), 2)
}

#[test]
fn every_lane_converts_its_own_rows() -> anyhow::Result<()> {
    assert_eq!(lakehouse_domain::hub_family_lane_error(), None);
    let mut lanes = Vec::new();
    for lane in lakehouse_domain::hub_family_lanes() {
        lanes.push((crate::hub_family_silver_export::layout(lane)?, &lane.table));
    }
    let folders = lakehouse_domain::FOLDER_LANES.iter();
    for lane in folders.filter(|lane| lane.header.is_empty()) {
        lanes.push((
            crate::hub_family_silver_export::folder_layout(lane)?,
            lane.table,
        ));
    }
    for (layout, table) in lanes {
        if layout.parcel_link.is_some() {
            continue;
        }
        let name = table.table_name;
        let text = ["0", "1", "2"].map(|san| row(&layout, san)).join("\n");
        let report = convert_text(&layout, &text).with_context(|| name.to_string())?;
        assert_eq!(report["rows_emitted"], 3, "{name}");
        // HUB 대지구분 2 (블록) names no cadastral lot.
        assert_eq!(report["pnu_ok"], 2, "{name}");
        let rows = report["decoded_rows"].as_array().context("expected rows")?;
        assert_eq!(rows[0]["pnu"], "9999900101100120003", "{name}");
        assert_eq!(rows[1]["pnu"], "9999900101200120003", "{name}");
        assert!(rows[2]["pnu"].is_null(), "{name}");
        let line = row(&layout, "0");
        let fields = line.split('|').collect::<Vec<_>>();
        for (column, held) in &layout.columns {
            assert_eq!(rows[0][column], fields[held.index], "{name}: {column}");
        }
        // Every column the export writes is one the lane's Silver table declares.
        for column in rows[0].as_object().context("row")?.keys() {
            assert!(
                table.columns.iter().any(|held| held.name == column),
                "{column} is not a column of {name}"
            );
        }
    }
    Ok(())
}

/// 건축인허가 지역지구 2026-11: 1,217,808 of 12,925,971 rows hold a zone and neither a number nor a 지번.
#[test]
fn a_row_with_neither_its_key_nor_a_lot_is_counted_and_left_out() -> anyhow::Result<()> {
    let mut layouts = vec![crate::hub_family_silver_export::folder_layout_of(
        "building-permit-demolition-loss",
    )?];
    for lane in lakehouse_domain::hub_family_lanes() {
        layouts.push(crate::hub_family_silver_export::layout(lane)?);
    }
    for layout in layouts {
        let line = row(&layout, "0");
        // The row with only these of its key and lot filled.
        let keeping = |kept: Option<usize>| {
            line.split('|')
                .enumerate()
                .map(|(at, field)| {
                    if layout.identity.contains(&at) && kept != Some(at) {
                        " "
                    } else {
                        field
                    }
                })
                .collect::<Vec<_>>()
                .join("|")
        };
        let said = layout.identity.iter().map(|&at| keeping(Some(at)));
        let text = std::iter::once(keeping(None))
            .chain(said)
            .collect::<Vec<_>>()
            .join("\n");
        let report = convert_text(&layout, &text).with_context(|| layout.source.clone())?;
        assert_eq!(report["rows_emitted"], layout.identity.len());
        assert_eq!(
            report["rejected_row_reasons"],
            json!({ NO_NUMBER_AND_NO_LOT: 1 }),
            "{}",
            layout.source
        );
    }
    Ok(())
}

/// 건축인허가 전유공용면적 2026-10: a value's line break cut 10 rows in two.
#[test]
fn a_row_a_line_break_cut_is_joined_and_an_overfull_join_is_refused() -> anyhow::Result<()> {
    let lane = lakehouse_domain::hub_family_lanes()
        .iter()
        .find(|lane| lane.source_document.contains("\"joins_broken_lines\":true"))
        .context("a family lane joins broken lines")?;
    let layout = crate::hub_family_silver_export::layout(lane)?;
    assert!(layout.joins_broken_lines);
    let whole = row(&layout, "0");
    // Cut inside the second-to-last column: the first line is one column short.
    let cut = whole.rfind('|').context("a row has columns")?;
    let broken = format!("{}가\n나{}", &whole[..cut], &whole[cut..]);
    let after = row(&layout, "1");
    // A short line whose join overfills the row takes the next line with it, and both are refused.
    let short = whole[..cut].to_owned();
    let text = [
        broken.as_str(),
        after.as_str(),
        short.as_str(),
        after.as_str(),
    ]
    .join("\n");
    let report = convert_text(&layout, &text)?;
    assert_eq!(report["rows_emitted"], 2);
    assert_eq!(report["joined_lines"], 2);
    assert_eq!(report["rejected_rows"], 1);
    assert_eq!(report["rows_read"], 3);
    let rows = report["decoded_rows"].as_array().context("expected rows")?;
    assert_eq!(rows[0]["source_line_number"], 1);
    assert_eq!(rows[1]["source_line_number"], 3);
    let (name, _) = layout
        .columns
        .iter()
        .find(|(_, column)| column.index == layout.column_count - 2)
        .context("the cut column is one the lane reads")?;
    let joined = rows[0][name]
        .as_str()
        .context("the joined row's cut column")?;
    assert!(joined.ends_with("가\n나"), "{joined:?}");
    Ok(())
}
