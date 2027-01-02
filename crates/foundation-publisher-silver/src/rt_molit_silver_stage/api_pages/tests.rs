//! An API object stages as the export does: its items in the Silver columns, its unresolved names and
//! foreign months rejected with their reasons, never dropped. Synthetic 시도 99 only.

use std::io::Write as _;

use anyhow::Context;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;
use serde_json::{json, Value};

use super::super::{
    api_month_of, reference_from_loaded, stage_export, PlannedObject, RtMolitSource, Staged,
    COLUMNS_SQL, TABLE,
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

/// A stage with the code tables of one 법정동 and the API object `pages` of `dataset` written into it,
/// with no quarantine bound (an object mostly rejected stages no row: its own tests below and the
/// export's).
fn stage_pages(
    dataset: &str,
    pages: &[Value],
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage, Staged)> {
    stage_pages_bounded(dataset, pages, 1.0)
}

/// `stage_pages` under the quarantine bound `max_rejected_share`.
fn stage_pages_bounded(
    dataset: &str,
    pages: &[Value],
    max_rejected_share: f64,
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage, Staged)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&format!(
        "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
           effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE code_current_read (code VARCHAR, level VARCHAR, current_code VARCHAR, status VARCHAR, \
           hops INTEGER, last_hop_effective VARCHAR); \
         CREATE TABLE code_names AS SELECT * FROM (VALUES ('9900000000', '합성도', '존재'), \
           ('9999900000', '{SIGUNGU_NAME}', '존재'), ('{DONG}', '{DONG_NAME}', '존재')) AS t(region_cd, full_name, status);"
    ))?;
    reference_from_loaded(&stage)?;
    let path = stage.directory().join("pages.gz");
    std::fs::write(&path, object_bytes(pages)?)?;
    let object = PlannedObject {
        object_key: format!("bronze/source=datagokr__{dataset}/x-209904--sha256-synthetic.gz"),
        landing: String::new(),
        dataset: dataset.to_owned(),
        month: "209904".to_owned(),
        source_snapshot_id: "20990501T000000Z".to_owned(),
        path,
    };
    let mut source = RtMolitSource::compiled()?;
    source.max_rejected_share = max_rejected_share;
    let contract = industrial_complex_lakehouse_contract_by_table_name(TABLE.as_str())
        .context("the table's contract")?;
    let staged = stage_export(&stage, contract, &object, 0, (&source, INGESTED))?;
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
    // The rejected table keeps each item as it came, with its place in the object: one page holds
    // them all, and each is its own line of the table's key (source_record_id, source_line_number).
    let kept = rows(
        &stage,
        "SELECT raw_line, CAST(source_line_number AS VARCHAR) FROM rt_rejected_0 ORDER BY reason",
    )?;
    assert!(
        kept.iter()
            .all(|row| row[0].as_deref().is_some_and(|raw| raw.starts_with('{'))),
        "{kept:?}"
    );
    let lines: Vec<Option<&str>> = kept.iter().map(|row| row[1].as_deref()).collect();
    assert_eq!(lines, [Some("4"), Some("3"), Some("2")]);
    Ok(())
}

#[test]
fn a_deal_whose_address_is_not_held_is_its_own_reject_not_its_objects() -> anyhow::Result<()> {
    // Under the contract's bound (one line in a thousand), one deal of four whose 법정동 name the code
    // list does not hold stays that deal's reject; the other three load.
    let share = RtMolitSource::compiled()?.max_rejected_share;
    let unplaced = json!({"item": [
        land("12-3", 4, "99999", "합성면 가상리"),
        land("12-4", 4, "99999", "합성면 가상리"),
        land("12-5", 4, "99999", "합성면 가상리"),
        land("12-6", 4, "99999", "없는면 없는리"),
    ]});
    let (_directory, _stage, staged) = stage_pages_bounded(
        "real_transaction_land_trade",
        &[page("000", &unplaced)],
        share,
    )?;
    assert_eq!(staged.quarantined, None, "{staged:?}");
    assert_eq!((staged.rows, staged.rejected), (3, 1), "{staged:?}");
    // A deal of another month is a broken line of the object: one of four quarantines it whole.
    let foreign = json!({"item": [
        land("12-3", 4, "99999", "합성면 가상리"),
        land("12-4", 4, "99999", "합성면 가상리"),
        land("12-5", 4, "99999", "합성면 가상리"),
        land("12-6", 5, "99999", "합성면 가상리"),
    ]});
    let (_directory, _stage, staged) = stage_pages_bounded(
        "real_transaction_land_trade",
        &[page("000", &foreign)],
        share,
    )?;
    assert!(
        staged
            .quarantined
            .as_deref()
            .is_some_and(|reason| reason.starts_with("export_quarantined")),
        "{staged:?}"
    );
    assert_eq!(staged.rows, 0, "{staged:?}");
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
    let items = json!({"item": [rent("0"), rent("50"), rent(""), rent("미정")]});
    let (_directory, stage, staged) =
        stage_pages("real_transaction_apartment_rent", &[page("000", &items)])?;
    assert_eq!(staged.rows, 4, "{staged:?}");
    let kinds = rows(&stage, "SELECT rent_kind, CAST(monthly_rent_10k_krw AS VARCHAR) FROM rt_deals_0 ORDER BY monthly_rent_10k_krw NULLS LAST")?;
    let kinds: Vec<_> = kinds.iter().map(|row| row[0].as_deref()).collect();
    assert_eq!(kinds, [Some("전세"), Some("월세"), None, None]);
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
