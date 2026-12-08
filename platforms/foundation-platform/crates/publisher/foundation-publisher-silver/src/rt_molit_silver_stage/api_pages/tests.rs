//! An API object stages as the export does: its items in the Silver columns, its unresolved names and
//! foreign months rejected with their reasons, never dropped. Synthetic 시도 99 only.

use std::io::Write as _;

use anyhow::Context;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;
use serde_json::{json, Value};

use super::super::{
    api_month_of, merge_month, reference_from_loaded, stage_export, Matched, MonthSource,
    ObjectFormat, PlannedObject, RtMolitSource, Staged, COLUMNS_SQL, TABLE,
};
use super::ApiFieldMap;
use crate::duckdb_parquet_stage::DuckDbParquetStage;

const DONG: &str = "9999933021";
const SIGUNGU_NAME: &str = "합성도 합성시";
const DONG_NAME: &str = "합성도 합성시 합성면 가상리";
const INGESTED: i64 = 4_081_363_200;

/// One page as the lane writes it: the raw body of the provider's answer.
fn page(code: &str, items: &Value) -> Value {
    let body = json!({"response": {"header": {"resultCode": code, "resultMsg": "OK"},
                                   "body": {"items": items, "numOfRows": 1000, "pageNo": 1, "totalCount": 0}}});
    json!({"http_status": 200, "operation": "synthetic", "request": {"LAWD_CD": "99999", "DEAL_YMD": "209904"},
           "requested_at_utc": "2099-05-01T00:00:00Z", "body": body.to_string()})
}

fn object_bytes(pages: &[Value]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for page in pages {
        writeln!(encoder, "{page}")?;
    }
    Ok(encoder.finish()?)
}

fn land(jibun: &str, month: u32, sgg: &str, umd: &str) -> Value {
    json!({"sggCd": sgg, "umdNm": umd, "jibun": jibun, "jimok": "공장용지", "landUse": "일반공업",
           "dealArea": "1,234.5", "dealAmount": " 50,000", "dealYear": 2099, "dealMonth": month, "dealDay": 5,
           "shareDealingType": "", "cdealType": "", "cdealDay": "", "dealingGbn": "중개거래",
           "estateAgentSggNm": SIGUNGU_NAME, "sggNm": "합성시"})
}

/// A stage with the code tables of one 법정동 and the API object `pages` of `dataset` written into it.
fn stage_pages(
    dataset: &str,
    pages: &[Value],
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage, Staged)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&format!(
        "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
           effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE code_names AS SELECT * FROM (VALUES ('9900000000', '합성도', '존재'), \
           ('9999900000', '{SIGUNGU_NAME}', '존재'), ('{DONG}', '{DONG_NAME}', '존재')) AS t(region_cd, full_name, status);"
    ))?;
    reference_from_loaded(&stage)?;
    let path = stage.directory().join("pages.gz");
    std::fs::write(&path, object_bytes(pages)?)?;
    let object = PlannedObject {
        object_key: format!("bronze/source=datagokr__{dataset}/x-209904--sha256-synthetic.gz"),
        dataset: dataset.to_owned(),
        month: "209904".to_owned(),
        source_snapshot_id: "20990501T000000Z".to_owned(),
        path,
        format: ObjectFormat::ApiPages,
    };
    // The quarantine bound (an object mostly rejected stages no row) has its own tests in the export's.
    let mut source = RtMolitSource::compiled()?;
    source.max_rejected_share = 1.0;
    let contract = industrial_complex_lakehouse_contract_by_table_name(TABLE)
        .context("the table's contract")?;
    let work = stage.directory().to_owned();
    let staged = stage_export(&stage, contract, &object, 0, (&source, INGESTED, &work))?;
    Ok((directory, stage, staged))
}

fn rows(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<Vec<Option<String>>>> {
    let connection = stage.connection();
    let mut statement = connection.prepare(query)?;
    let columns = statement.column_count();
    let found = statement
        .query_map([], |row| {
            (0..columns)
                .map(|index| row.get::<_, Option<String>>(index))
                .collect::<Result<Vec<_>, _>>()
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

#[test]
fn an_items_fields_land_in_the_silver_columns_the_export_fills() -> anyhow::Result<()> {
    let items = json!({"item": [land("12-3", 4, "99999", "합성면 가상리"), land("3**", 4, "99999", "합성면 가상리")]});
    let (_directory, stage, staged) =
        stage_pages("real_transaction_land_trade", &[page("000", &items)])?;
    assert!(!staged.refused, "{staged:?}");
    assert_eq!((staged.rows, staged.rejected), (2, 0));
    assert!(
        staged.unrepresented_fields.contains(&"sggNm".to_owned()),
        "{staged:?}"
    );
    let found = rows(
        &stage,
        "SELECT CAST(deal_date AS VARCHAR), CAST(deal_amount_10k_krw AS VARCHAR), CAST(land_area_m2 AS VARCHAR), \
                land_area_kind, jimok, land_use, rt_current_code, pnu, rt_reason, address_raw \
         FROM rt_deals_0 ORDER BY source_line_number, row_key",
    )?;
    let lot = found
        .iter()
        .find(|row| row[7].is_some())
        .context("the unmasked lot")?;
    assert_eq!(lot[0].as_deref(), Some("2099-04-05"));
    assert_eq!(lot[1].as_deref(), Some("50000"));
    assert_eq!(lot[2].as_deref(), Some("1234.5"));
    assert_eq!(lot[3].as_deref(), Some("deal"));
    assert_eq!(
        (lot[4].as_deref(), lot[5].as_deref()),
        (Some("공장용지"), Some("일반공업"))
    );
    assert_eq!(lot[6].as_deref(), Some(DONG));
    assert_eq!(lot[7].as_deref(), Some("9999933021100120003"));
    assert_eq!(lot[9].as_deref(), Some(DONG_NAME));
    let masked = found
        .iter()
        .find(|row| row[7].is_none())
        .context("the masked lot")?;
    assert_eq!(masked[8].as_deref(), Some("jibun_masked"));
    Ok(())
}

#[test]
fn an_unresolved_name_or_a_foreign_month_is_rejected_with_its_reason() -> anyhow::Result<()> {
    let items = json!({"item": [
        land("12-3", 4, "99999", "합성면 가상리"),
        land("12-4", 4, "88888", "합성면 가상리"),
        land("12-5", 4, "99999", "없는면 없는리"),
        land("12-6", 5, "99999", "합성면 가상리"),
    ]});
    let (_directory, stage, staged) =
        stage_pages("real_transaction_land_trade", &[page("000", &items)])?;
    assert_eq!((staged.rows, staged.rejected), (1, 3), "{staged:?}");
    let reasons: Vec<String> = staged.rejected_reasons.iter().cloned().collect();
    assert_eq!(
        reasons,
        [
            "deal_month_outside_export",
            "legal_dong_name_not_found",
            "sigungu_code_not_found"
        ]
    );
    // The rejected table keeps each item as it came, with its page's line.
    let kept = rows(
        &stage,
        "SELECT raw_line, CAST(source_line_number AS VARCHAR) FROM rt_rejected_0 ORDER BY reason",
    )?;
    assert!(kept.iter().all(
        |row| row[0].as_deref().is_some_and(|raw| raw.starts_with('{'))
            && row[1].as_deref() == Some("1")
    ));
    Ok(())
}

#[test]
fn the_rent_kind_is_derived_and_an_empty_month_stages_nothing() -> anyhow::Result<()> {
    let rent = |monthly: &str| {
        json!({"sggCd": "99999", "umdNm": "합성면 가상리", "jibun": "7", "aptNm": "합성", "excluUseAr": "59.9",
               "floor": "3", "deposit": "30,000", "monthlyRent": monthly, "dealYear": "2099", "dealMonth": "04",
               "dealDay": "9", "contractTerm": "", "contractType": "", "useRRRight": "", "preDeposit": "",
               "preMonthlyRent": "", "buildYear": "2001"})
    };
    let items = json!({"item": [rent("0"), rent("50")]});
    let (_directory, stage, staged) =
        stage_pages("real_transaction_apartment_rent", &[page("000", &items)])?;
    assert_eq!(staged.rows, 2, "{staged:?}");
    let kinds = rows(&stage, "SELECT rent_kind, CAST(monthly_rent_10k_krw AS VARCHAR) FROM rt_deals_0 ORDER BY monthly_rent_10k_krw")?;
    assert_eq!(kinds[0][0].as_deref(), Some("전세"));
    assert_eq!(kinds[1][0].as_deref(), Some("월세"));
    // A month with no deal writes `items` as "": no row, nothing rejected, not refused.
    let (_directory, _stage, empty) =
        stage_pages("real_transaction_land_trade", &[page("000", &json!(""))])?;
    assert_eq!((empty.rows, empty.rejected, empty.refused), (0, 0, false));
    Ok(())
}

#[test]
fn a_page_that_did_not_answer_refuses_the_object_whole() -> anyhow::Result<()> {
    let items = json!({"item": [land("12-3", 4, "99999", "합성면 가상리")]});
    let (_directory, _stage, staged) = stage_pages(
        "real_transaction_land_trade",
        &[page("000", &items), page("22", &json!(""))],
    )?;
    assert!(staged.refused, "{staged:?}");
    assert_eq!(staged.rows, 0);
    Ok(())
}

#[test]
fn every_mapped_header_is_one_the_column_rules_read() -> anyhow::Result<()> {
    let map = ApiFieldMap::compiled()?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(COLUMNS_SQL)?;
    let known: Vec<String> = rows(
        &stage,
        "SELECT header FROM rt_csv_columns UNION SELECT header FROM rt_known_elsewhere",
    )?
    .into_iter()
    .filter_map(|row| row.into_iter().next().flatten())
    .collect();
    for kind in map.kinds() {
        for header in map.headers(kind)? {
            assert!(
                header == "시군구" || header == "전월세구분" || known.contains(&header),
                "{kind}: {header} is no header the column rules read"
            );
        }
    }
    assert_eq!(map.kinds().len(), 12, "the twelve kinds of the RTMS lane");
    Ok(())
}

#[test]
fn an_api_objects_month_is_in_its_key() -> anyhow::Result<()> {
    assert_eq!(
        api_month_of("bronze/source=datagokr__real_transaction_land_trade/real-transaction-land-trade-202610--sha256-ab.gz")?,
        "202610"
    );
    assert!(api_month_of(
        "bronze/source=datagokr__real_transaction_land_trade/period=2026-10/x.csv"
    )
    .is_err());
    Ok(())
}

/// The bulk export of 209904's 토지 매매 (synthetic): 12-3 and 12-4, which the API items below hold as well, written
/// as the export writes them (`1,234.50`, `-`) with the column only the export carries (도로조건), and 12-9, which the
/// API does not hold.
const LAND_EXPORT: &str = r#""□ 본 자료는 합성 자료입니다 (synthetic)"
"□ 검색조건"
"계약일자 : 2099-04-01 ~ 2099-04-30"
"실거래구분 : 토지"

"NO","시군구","번지","지목","용도지역","도로조건","계약년월","계약일","계약면적","거래금액(만원)","지분구분","해제사유발생일","거래유형","중개사소재지"
"1","합성도 합성시 합성면 가상리","12-3","공장용지","일반공업","8m미만","209904","5","1,234.50","50,000","-","-","중개거래","합성도 합성시"
"2","합성도 합성시 합성면 가상리","12-4","공장용지","일반공업","8m미만","209904","5","1,234.5","50,000","-","-","중개거래","합성도 합성시"
"3","합성도 합성시 합성면 가상리","12-9","공장용지","일반공업","8m미만","209904","5","1,234.5","70,000","-","-","중개거래","합성도 합성시"
"#;

/// A stage with both sources of 209904's 토지 매매 staged, the API object first when `api_first`, and merged with
/// the API asked last when `api_later` (root ADR-0349 addendum).
fn merged(
    api_first: bool,
    api_later: bool,
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage, Matched)> {
    let dataset = "real_transaction_land_trade";
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&format!(
        "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
           effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE code_names AS SELECT * FROM (VALUES ('9900000000', '합성도', '존재'), \
           ('9999900000', '{SIGUNGU_NAME}', '존재'), ('{DONG}', '{DONG_NAME}', '존재')) AS t(region_cd, full_name, status);"
    ))?;
    reference_from_loaded(&stage)?;
    let mut cancelled = land("12-4", 4, "99999", "합성면 가상리");
    cancelled["cdealType"] = json!("O");
    cancelled["cdealDay"] = json!("99.04.25");
    let api_path = stage.directory().join("pages.gz");
    std::fs::write(
        &api_path,
        object_bytes(&[page(
            "000",
            &json!({"item": [land("12-3", 4, "99999", "합성면 가상리"), cancelled,
                             land("12-7", 4, "99999", "합성면 가상리")]}),
        )])?,
    )?;
    let bulk_path = stage.directory().join("export.csv");
    std::fs::write(
        &bulk_path,
        encoding_rs::EUC_KR.encode(LAND_EXPORT).0.as_ref(),
    )?;
    let api = PlannedObject {
        object_key: format!("bronze/source=datagokr__{dataset}/x-209904--sha256-synthetic.gz"),
        dataset: dataset.to_owned(),
        month: "209904".to_owned(),
        source_snapshot_id: "20990502T000000Z".to_owned(),
        path: api_path,
        format: ObjectFormat::ApiPages,
    };
    let bulk = PlannedObject {
        object_key: format!(
            "bronze/source=rtmolitgokr__{dataset}/period=2099-04/scope=nationwide/export--sha256-synthetic.csv"
        ),
        dataset: dataset.to_owned(),
        month: "209904".to_owned(),
        source_snapshot_id: "20990501T000000Z".to_owned(),
        path: bulk_path,
        format: ObjectFormat::ExportCsv,
    };
    let mut source = RtMolitSource::compiled()?;
    source.max_rejected_share = 1.0;
    let contract = industrial_complex_lakehouse_contract_by_table_name(TABLE)
        .context("the table's contract")?;
    let work = stage.directory().to_owned();
    let (api_index, bulk_index) = if api_first { (0, 1) } else { (1, 0) };
    for (object, index) in if api_first {
        [(&api, api_index), (&bulk, bulk_index)]
    } else {
        [(&bulk, bulk_index), (&api, api_index)]
    } {
        let staged = stage_export(&stage, contract, object, index, (&source, INGESTED, &work))?;
        assert!(
            !staged.refused && staged.quarantined.is_none(),
            "{staged:?}"
        );
    }
    let matched = merge_month(
        &stage,
        &source,
        (
            Some(MonthSource {
                index: bulk_index,
                collected_last: false,
            }),
            Some(MonthSource {
                index: api_index,
                collected_last: api_later,
            }),
        ),
        2,
    )?;
    Ok((directory, stage, matched))
}

/// The merged rows: 지번, 도로조건, cancelled, the 해제사유발생일 field and the source of the row's attributes.
fn merged_rows(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<Vec<Option<String>>>> {
    rows(
        stage,
        "SELECT jibun_raw, road_condition, CAST(cancelled AS VARCHAR), \
                json_extract_string(provider_fields_json, '$.\"해제사유발생일\"'), \
                split_part(source_record_id, '__', 1), row_key \
         FROM rt_deals_2 ORDER BY jibun_raw",
    )
}

#[test]
fn both_sources_name_a_transaction_alike_and_the_bulk_exports_attributes_win() -> anyhow::Result<()>
{
    let (_directory, stage, matched) = merged(false, true)?;
    assert_eq!(
        matched,
        Matched {
            both: 2,
            first_only: 1,
            second_only: 1
        },
        "12-3 and 12-4 are one transaction whichever source names them, though the export writes 1,234.50 and -"
    );
    let found = merged_rows(&stage)?;
    let view: Vec<Vec<Option<&str>>> = found
        .iter()
        .map(|row| [0, 1, 2, 4].iter().map(|at| row[*at].as_deref()).collect())
        .collect();
    assert_eq!(
        view,
        [
            vec![
                Some("12-3"),
                Some("8m미만"),
                Some("false"),
                Some("bronze/source=rtmolitgokr")
            ],
            // Held by both, asked last of the API: its cancellation.
            vec![
                Some("12-4"),
                Some("8m미만"),
                Some("true"),
                Some("bronze/source=rtmolitgokr")
            ],
            // Held by the API only: its own attributes, without the export's 도로조건.
            vec![
                Some("12-7"),
                None,
                Some("false"),
                Some("bronze/source=datagokr")
            ],
            vec![
                Some("12-9"),
                Some("8m미만"),
                Some("false"),
                Some("bronze/source=rtmolitgokr")
            ],
        ]
    );
    // The export's own fields, the API's cancellation patched in; the export's as it writes them where both agree.
    assert_eq!(found[0][3].as_deref(), Some("-"));
    assert_eq!(found[1][3].as_deref(), Some("99.04.25"));
    // The API asked first: the export, asked after it, says 12-4 stands.
    let (_directory, earlier, _) = merged(false, false)?;
    assert_eq!(merged_rows(&earlier)?[1][2].as_deref(), Some("false"));
    Ok(())
}

#[test]
fn a_months_rows_do_not_depend_on_the_order_its_sources_were_read_in() -> anyhow::Result<()> {
    for api_later in [false, true] {
        let (_first, bulk_first, _) = merged(false, api_later)?;
        let (_second, api_first, _) = merged(true, api_later)?;
        let all = "SELECT CAST(to_json(d) AS VARCHAR) FROM rt_deals_2 d ORDER BY row_key";
        assert_eq!(
            rows(&bulk_first, all)?,
            rows(&api_first, all)?,
            "api_later {api_later}"
        );
    }
    Ok(())
}

#[test]
fn the_mutable_headers_fill_the_columns_the_merge_takes_from_the_source_asked_last(
) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(COLUMNS_SQL)?;
    let source = RtMolitSource::compiled()?;
    let headers = source
        .mutable_columns
        .iter()
        .map(|header| format!("'{header}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let targets = rows(
        &stage,
        &format!("SELECT DISTINCT target FROM rt_csv_columns WHERE header IN ({headers}) ORDER BY target"),
    )?;
    assert_eq!(
        targets,
        [
            vec![Some("cancel_date".to_owned())],
            vec![Some("registration_date".to_owned())]
        ],
        "merge.sql takes cancel_date, registration_date and cancelled from the source asked last"
    );
    Ok(())
}
