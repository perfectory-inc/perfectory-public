//! The daily changes over synthetic files (reserved 99999 codes and 2099 dates only).

use std::io::Write as _;

use super::super::{export_changes, folder_lane, handoff_body, InputSource, OutputSink};
use super::*;

const FOREST: &str = "고유번호,법정동코드,법정동명,지번,대장구분코드,대장구분명,지목코드,지목,면적,소유구분코드,소유구분명,소유(공유)인수,축척구분코드,축척구분명,데이터기준일자,변동순번,입력구분,원천시도시군구코드";
const RIGHT: &str = "고유번호|대지권일련번호|법정동코드|법정동명|지번|대장구분코드|대장구분명|건축물명|동명|층명|호명|실명|대지권비율|폐쇄구분코드|폐쇄구분명|관련토지소재지코드|데이터기준일자|변동순번|입력구분|원천시도시군구코드";
const TRANSFER: &str = "고유번호,법정동코드,법정동명,대장구분코드,대장구분명,지번,토지이동이력순번,폐쇄순번,지목코드,지목,토지면적,토지이동사유코드,토지이동사유,토지이동일자,토지이동말소일자,토지이력순번,데이터기준일자,변동순번,입력구분,원천시도시군구코드";

/// The handoff of `days`, each a file of `member_<n>` and its lines, as `(key, area, removal, record suffix)` rows.
async fn last_changes(
    lane: &'static Lane,
    (prefix, header): (&str, &str),
    days: &[&[String]],
) -> anyhow::Result<(ExportReport, Vec<serde_json::Value>)> {
    let temp = std::env::temp_dir().join(format!("land-changes-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp)?;
    let mut inputs = Vec::new();
    for (day, lines) in days.iter().enumerate() {
        let path = temp.join(format!("{day}.zip"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
        let options = zip::write::FileOptions::<()>::default();
        // A day's ZIP may hold the same lines as a sheet beside them.
        zip.start_file(format!("{prefix}00_2099120{}.xlsx", day + 1), options)?;
        zip.start_file(format!("{prefix}00_2099120{}.csv", day + 1), options)?;
        let text = format!("{header}\r\n{}\r\n", lines.join("\r\n"));
        zip.write_all(&encoding_rs::EUC_KR.encode(&text).0)?;
        zip.finish()?;
        inputs.push(InputSource::LocalPath(path));
    }
    let output = temp.join("handoff.parquet");
    let config = ExportConfig {
        input: inputs.last().context("a day")?.clone(),
        output: OutputSink::LocalPath(output.clone()),
        summary_path: None,
        source_snapshot_id: "SYNTHETIC:20991201n20991202n00002".into(),
    };
    let report = export_changes(&config, inputs, lane, None).await?;
    let rows = handoff_body(&output)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<_>, _>>()?;
    std::fs::remove_dir_all(temp)?;
    Ok((report, rows))
}

/// `(key, content, removal marker, the kind of the first change)`.
fn told(row: &serde_json::Value, key: &str, content: &str) -> (String, String, bool, String) {
    let removal = silver_changes::removal_column(
        folder_lane("export-land-forest-ledger-silver-handoff")
            .unwrap()
            .contract,
    )
    .unwrap_or_default();
    let text = |name: &str| {
        row[name]
            .as_str()
            .map_or_else(|| row[name].to_string(), str::to_owned)
    };
    (
        text(key),
        text(content),
        !row[removal].is_null(),
        text("source_record_id")
            .rsplit('#')
            .next()
            .unwrap_or_default()
            .to_owned(),
    )
}

#[tokio::test]
async fn the_last_change_of_a_parcel_stands_by_its_number_not_by_its_line() -> anyhow::Result<()> {
    let line = |lot: u32, area: &str, number: &str, kind: &str| {
        let name = if kind == "D" {
            ",,,,,,,,"
        } else {
            "05,임야,AREA,01,개인,1,03,6000분의1"
        };
        format!(
            "99999380292044500{lot:02},9999938029,가상리,산{lot},2,임야대장,{},2099-12-01,{number},{kind},99999",
            if kind == "D" { ",,,,,,,".to_owned() } else { name.replace("AREA", area) }
        )
    };
    let (report, rows) = last_changes(
        folder_lane("export-land-forest-ledger-silver-handoff").unwrap(),
        ("CH_D003_", FOREST),
        &[
            // The file lists the later change first, and writes a number with commas.
            &[
                line(1, "20", "\"1,002\"", "U"),
                line(1, "10", "1001", "I"),
                line(2, "30", "1003", "I"),
                line(3, "", "1004", "D"),
            ],
            // Ended the day after; an area that is no number leaves its parcel standing without one.
            &[line(2, "", "1005", "D"), line(4, "넓이", "1006", "U")],
        ],
    )
    .await?;
    let of = |key: &str, area: &str, removed: bool, first: &str| {
        (key.to_owned(), area.to_owned(), removed, first.to_owned())
    };
    assert_eq!(
        rows.iter()
            .map(|row| told(row, "pnu", "area_m2"))
            .collect::<Vec<_>>(),
        [
            of("9999938029204450001", "20.0", false, "I"),
            of("9999938029204450002", "null", true, "I"),
            of("9999938029204450003", "null", true, "D"),
            of("9999938029204450004", "null", false, "U"),
        ]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (6, 4));
    assert_eq!(report.rejected_row_reasons.get("duplicate_key"), Some(&2));
    assert_eq!(
        serde_json::json!(report.unread_values),
        serde_json::json!({"area_m2": {"written": 4, "unread": 1}, "co_owner_count": {"written": 4, "unread": 0}})
    );
    Ok(())
}

#[tokio::test]
async fn an_event_ended_by_its_own_number_alone_is_handed_on_by_that_number() -> anyhow::Result<()>
{
    let line = |event: u32, number: u32, kind: &str| {
        if kind == "D" {
            return format!(",,,,,,{event},,,,,,,,,,2099-12-01,{number},D,99999");
        }
        format!("9999938029200010000,9999938029,가상리,2,임야대장,산1,{event},000,05,임야,10,01,신규,2099-12-01,,00{event},2099-12-01,{number},{kind},99999")
    };
    let (report, rows) = last_changes(
        folder_lane("export-land-transfer-history-silver-handoff").unwrap(),
        ("CH_D157_", TRANSFER),
        &[
            // Ended and given again the same day; ended for good; given and then ended.
            &[
                line(1, 2, "I"),
                line(1, 1, "D"),
                line(2, 3, "D"),
                line(3, 4, "I"),
                line(3, 5, "D"),
            ],
        ],
    )
    .await?;
    let mut told: Vec<_> = rows
        .iter()
        .map(|row| told(row, "pnu", "transfer_history_seq"))
        .collect();
    told.sort();
    let ended = |event: &str| {
        (
            KEY_NOT_GIVEN.to_owned(),
            event.to_owned(),
            true,
            "D".to_owned(),
        )
    };
    assert_eq!(
        told,
        [
            ended("1"),
            ended("2"),
            ended("3"),
            (
                "9999938029200010000".to_owned(),
                "1".to_owned(),
                false,
                "I".to_owned()
            ),
        ]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (5, 4));
    Ok(())
}

#[tokio::test]
async fn a_right_closed_or_of_a_closed_ledger_is_ended_and_units_are_told_apart(
) -> anyhow::Result<()> {
    let line = |unit: &str, ledger: &str, closed: &str, number: u32, kind: &str| {
        format!("9999938029100010000|1|9999938029|가상리|1|{ledger}|토지대장|가상아파트||1|{unit}||10/100|{closed}|상태||2099-12-01|{number}|{kind}|99999")
    };
    let (report, rows) = last_changes(
        folder_lane("export-land-right-registration-silver-handoff").unwrap(),
        ("CH_D006_", RIGHT),
        &[&[
            line("101", "1", "0", 1, "I"),
            line("102", "1", "1", 2, "U"),
            line("103", "8", "0", 3, "I"),
            line("104", "1", "0", 4, "D"),
        ]],
    )
    .await?;
    assert_eq!(
        rows.iter()
            .map(|row| told(row, "ho_name", "right_serial_no"))
            .map(|(unit, _, removed, _)| (unit, removed))
            .collect::<Vec<_>>(),
        [("101", false), ("102", true), ("103", true), ("104", true)]
            .map(|(unit, removed)| (unit.to_owned(), removed))
    );
    assert!(report.rejected_row_reasons.is_empty());
    Ok(())
}
