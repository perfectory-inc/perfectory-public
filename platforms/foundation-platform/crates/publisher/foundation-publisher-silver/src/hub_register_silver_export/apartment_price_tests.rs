use super::*;
use std::io::Cursor;

fn convert_fixture(zip: Vec<u8>, rows_per_part: u64) -> anyhow::Result<Value> {
    test_support::convert_fixture(
        zip,
        crate::hub_family_silver_export::folder_layout_of("building-register-apartment-price")?,
        rows_per_part,
    )
}

fn fixture(text: &str) -> anyhow::Result<Vec<u8>> {
    test_support::fixture_named(text, "mart_djy_08.txt")
}

fn row(san: &str) -> String {
    format!("synthetic|2|집합|4|전유부|가상주소|가상도로| 이름,\"원문\" |99999|00101|{san}|0012|0003||||0|road|code|0|120||20090101|208000000|20220625")
}

#[test]
fn parts_written_by_parallel_workers_keep_the_source_order_and_count() -> anyhow::Result<()> {
    // The workers finish parts out of order; the manifest lists them by number, each holds the
    // next rows_per_part rows of the member, and a rejected row only moves a boundary.
    let mut text = String::new();
    for line in 1..=101 {
        if line == 50 {
            text.push_str("too|few|columns\n");
        } else {
            text.push_str(&row(if line % 2 == 0 { "1" } else { "0" }));
            text.push('\n');
        }
    }
    let result = convert_fixture(fixture(&text)?, 3)?;
    assert_eq!(result["rows_read"], 101);
    assert_eq!(result["rows_emitted"], 100);
    assert_eq!(result["rejected_rows"], 1);
    let parts = result["parts"].as_array().context("expected JSON array")?;
    assert_eq!(parts.len(), 34);
    for (index, part) in parts.iter().enumerate() {
        let name = part["object_key"].as_str().context("expected key")?;
        assert!(name.contains(&format!("/part-{:04}", index + 1)), "{name}");
        assert_eq!(part["rows"], if index == 33 { 1 } else { 3 });
    }
    let rows = result["decoded_rows"]
        .as_array()
        .context("expected JSON array")?;
    let lines = rows
        .iter()
        .map(|row| row["source_line_number"].as_u64().context("line number"))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let expected: Vec<u64> = (1..=101).filter(|line| *line != 50).collect();
    assert_eq!(lines, expected);
    for part in rows.chunks(3) {
        assert!(part
            .iter()
            .all(|row| row["source_part_id"] == part[0]["source_part_id"]));
    }
    Ok(())
}

#[test]
fn streams_zip64_counts_pnus_and_rotates() -> anyhow::Result<()> {
    let text = format!(
        "{}\r\n{}\n{}\n{}\n",
        row("0"),
        row("1"),
        row("2"),
        row("0").replace("99999", "bad")
    );
    let result = convert_fixture(fixture(&text)?, 2)?;
    assert_eq!(result["rows_read"], 4);
    assert_eq!(result["rows_emitted"], 4);
    assert_eq!(result["pnu_ok"], 2);
    assert_eq!(result["pnu_bad"], 2);
    assert_eq!(result["rejected_rows"], 0);
    assert_eq!(
        result["parts"]
            .as_array()
            .context("expected JSON array")?
            .len(),
        2
    );
    let rows = result["decoded_rows"]
        .as_array()
        .context("expected JSON array")?;
    assert_eq!(rows[0]["pnu"], "9999900101100120003");
    assert_eq!(rows[1]["pnu"], "9999900101200120003");
    assert!(rows[2]["pnu"].is_null());
    assert!(rows[3]["pnu"].is_null());
    assert_eq!(rows[0]["source_part_id"], rows[1]["source_part_id"]);
    assert_ne!(rows[1]["source_part_id"], rows[2]["source_part_id"]);
    assert_eq!(rows[3]["source_line_number"], 4);
    for row in rows {
        assert_eq!(row["source_record_id"], result["input_object_key"]);
        assert_eq!(row["source_snapshot_id"], "SYNTHETIC-test");
        // The one form the load takes (`release_compare_stage::typed`).
        assert!(chrono::NaiveDateTime::parse_from_str(
            row["ingested_at_utc"].as_str().context("timestamp")?,
            "%Y-%m-%dT%H:%M:%SZ"
        )
        .is_ok());
    }
    let columns: std::collections::BTreeSet<_> = rows[0]
        .as_object()
        .context("expected JSON object")?
        .keys()
        .map(String::as_str)
        .collect();
    // Every column of the table but the removal marker's, which only the compare writes.
    assert_eq!(
        columns,
        lakehouse_domain::SILVER_BUILDING_REGISTER_APARTMENT_PRICE
            .columns
            .iter()
            .map(|c| c.name)
            .filter(|name| *name != "row_state")
            .collect()
    );
    Ok(())
}

#[test]
fn refuses_first_row_layout_drift() -> anyhow::Result<()> {
    for text in [format!("{}|extra\n", row("0")), row("0").replace('|', ",")] {
        let error = convert_fixture(fixture(&text)?, 2)
            .err()
            .context("first row must refuse the file")?;
        assert!(
            error.to_string().contains("first row column count"),
            "{error:#}"
        );
    }
    Ok(())
}

#[test]
fn rejects_later_bad_width_without_losing_pnu_bad_rows() -> anyhow::Result<()> {
    let result = convert_fixture(
        fixture(&format!("{}\nshort|row\n{}", row("0"), row("2")))?,
        2,
    )?;
    assert_eq!(result["rows_read"], 3);
    assert_eq!(result["rows_emitted"], 2);
    assert_eq!(result["rejected_rows"], 1);
    assert_eq!(result["pnu_bad"], 1);
    assert_eq!(result["decoded_rows"][1]["source_line_number"], 3);
    assert_eq!(
        result["parts"]
            .as_array()
            .context("expected JSON array")?
            .len(),
        1
    );
    Ok(())
}

#[test]
fn crc_failure_after_rotation_does_not_publish_manifest() -> anyhow::Result<()> {
    let mut zip = fixture(&format!("{}\n{}\n{}\n", row("0"), row("0"), row("1")))?;
    let central = zip
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .context("expected fixture value")?;
    zip[central + 16] ^= 1;
    let error = convert_fixture(zip, 1)
        .err()
        .context("corrupt CRC must fail after writing parts")?;
    assert!(error.to_string().contains("CRC/size"), "{error:#}");
    Ok(())
}

#[test]
fn refuses_truncated_wrong_member_invalid_utf8_and_oversized_rows() -> anyhow::Result<()> {
    let mut truncated = fixture(&row("0"))?;
    truncated.truncate(truncated.len() - 22);
    assert!(convert_fixture(truncated, 2).is_err());
    let mut wrong_name = fixture(&row("0"))?;
    wrong_name[30] = b'x';
    assert!(convert_fixture(wrong_name, 2).is_err());
    let error = convert_fixture(fixture(&"x".repeat(1024 * 1024 + 1))?, 2)
        .err()
        .context("expected conversion failure")?;
    assert!(error.to_string().contains("max_row_bytes"));
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "mart_djy_08.txt",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )?;
    zip.write_all(&[0xff, b'\n'])?;
    let error = convert_fixture(zip.finish()?.into_inner(), 2)
        .err()
        .context("expected conversion failure")?;
    assert!(error.to_string().contains("UTF-8"));
    Ok(())
}

#[test]
fn the_vintage_is_the_provider_month_of_a_zip_of_this_source() -> anyhow::Result<()> {
    let layout =
        crate::hub_family_silver_export::folder_layout_of("building-register-apartment-price")?;
    let key = |name: &str| format!("{}/{name}", layout.source);
    assert_eq!(
        layout.vintage_of(&key(test_support::SYNTHETIC_ZIP))?,
        "209908"
    );
    for refused in [
        // another source's ZIP
        "bronze/source=hubgokr__building_register_exclusive_unit/OPN20990820SYNTHETIC.zip"
            .to_owned(),
        // no provider date, an impossible one, a nested path
        key("SYNTHETIC.zip"),
        key("OPN20990230SYNTHETIC.zip"),
        key("nested/OPN20990820SYNTHETIC.zip"),
    ] {
        assert!(layout.vintage_of(&refused).is_err(), "accepted {refused}");
    }
    Ok(())
}

#[test]
fn layout_refuses_duplicate_or_missing_positions() -> anyhow::Result<()> {
    let original =
        crate::hub_family_silver_export::folder_layout_of("building-register-apartment-price")?;
    let mut duplicate = original.clone();
    duplicate
        .columns
        .get_mut("price_won")
        .context("expected fixture value")?
        .index = 0;
    assert!(duplicate.validate().is_err());
    let mut out_of_range = original.clone();
    out_of_range
        .columns
        .get_mut("price_won")
        .context("expected fixture value")?
        .index = out_of_range.column_count;
    assert!(out_of_range.validate().is_err());
    let mut unsaid = original.clone();
    unsaid
        .unused
        .pop()
        .context("a column the lane leaves unread")?;
    assert!(unsaid.validate().is_err());
    let mut missing = original;
    missing.columns.remove("price_won");
    assert!(missing.validate().is_err());
    Ok(())
}

#[test]
fn the_hub_feed_placeholder_composes_no_pnu() -> anyhow::Result<()> {
    // 허브 원천 계약은 99999 를 허브 자리표시자로 선언한다: 고아 PNU 대신 NULL, pnu_bad 로 센다.
    let layout =
        crate::hub_family_silver_export::folder_layout_of("building-register-apartment-price")?;
    let crosswalk = crate::sigungu_crosswalk::baseline_crosswalk()?;
    let report = test_support::convert_fixture_via(fixture(&row("0"))?, layout, 2, &crosswalk)?;
    assert_eq!(report["pnu_ok"], 0);
    assert_eq!(report["pnu_bad"], 1);
    assert!(report["decoded_rows"][0]["pnu"].is_null());
    Ok(())
}

#[test]
fn empty_and_malformed_pnu_components_preserve_the_row() -> anyhow::Result<()> {
    let rows = ["|99999|00101|", "|0012|0003|"];
    for (needle, replacements) in [
        (rows[0], vec!["||00101|", "|999999|00101|", "|99999|한글|"]),
        (rows[1], vec!["||0003|", "|12345|0003|", "|0012||"]),
    ] {
        for replacement in replacements {
            let result = convert_fixture(fixture(&row("0").replace(needle, replacement))?, 2)?;
            assert_eq!(result["pnu_bad"], 1);
            assert_eq!(result["rows_emitted"], 1);
            assert!(result["decoded_rows"][0]["pnu"].is_null());
        }
    }
    Ok(())
}
