//! The load on synthetic RTMS API objects (시도 99, 2099 dates): the reader, the lots, the placement, the comparison
//! and the plan. Silver reads the RTMS API objects only; the reader's own cases
//! are in `api_pages/tests.rs`.

use std::collections::BTreeMap;
use std::io::Write as _;

use anyhow::Context;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;
use serde_json::{json, Value};

use super::*;

const DATASET: &str = "real_transaction_land_trade";
const MONTH: &str = "209904";
const OBJECT_KEY: &str =
    "bronze/source=datagokr__real_transaction_land_trade/real-transaction-land-trade-209904--sha256-synthetic.gz";
const DONG: &str = "9999933021";
const SIGUNGU_NAME: &str = "합성도 합성시";
const DONG_NAME: &str = "합성도 합성시 합성면 가상리";
const INGESTED: i64 = 4_081_363_200;

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no contract for {table}"))
}

/// A 토지 매매 item of 209904 on the lot `jibun` of the 리 `umd`.
fn item(jibun: &str, umd: &str) -> Value {
    json!({"sggCd": "99999", "umdNm": umd, "jibun": jibun, "jimok": "공장용지", "landUse": "일반공업",
           "dealArea": "1,234.5", "dealAmount": " 50,000", "dealYear": 2099, "dealMonth": 4, "dealDay": 5,
           "shareDealingType": "", "cdealType": "", "cdealDay": "", "dealingGbn": "중개거래",
           "estateAgentSggNm": SIGUNGU_NAME, "sggNm": "합성시"})
}

/// The object of `items` staged as export 0, quarantined above `max_rejected_share`, with the planned object.
fn staged_items(
    items: &[Value],
    max_rejected_share: f64,
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage, Staged, PlannedObject)> {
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
    let body = json!({"response": {"header": {"resultCode": "000", "resultMsg": "OK"},
                                   "body": {"items": {"item": items}, "numOfRows": 1000, "pageNo": 1,
                                            "totalCount": items.len()}}});
    let page = json!({"http_status": 200, "operation": "synthetic", "request": {"LAWD_CD": "99999", "DEAL_YMD": MONTH},
                      "requested_at_utc": "2099-05-01T00:00:00Z", "body": body.to_string()});
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    writeln!(encoder, "{page}")?;
    let path = stage.directory().join("pages.gz");
    std::fs::write(&path, encoder.finish()?)?;
    let object = PlannedObject {
        object_key: OBJECT_KEY.to_owned(),
        landing: String::new(),
        dataset: DATASET.to_owned(),
        month: MONTH.to_owned(),
        source_snapshot_id: "20990501T000000Z".to_owned(),
        path,
    };
    let mut source = RtMolitSource::compiled()?;
    source.max_rejected_share = max_rejected_share;
    let staged = stage_export(
        &stage,
        contract(TABLE.as_str())?,
        &object,
        0,
        (&source, INGESTED),
    )?;
    Ok((directory, stage, staged, object))
}

fn texts(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<Vec<Option<String>>>> {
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
fn a_field_is_written_as_pythons_json_writes_it() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(COLUMNS_SQL)?;
    // `json.dumps(chr(n), ensure_ascii=False)` for the characters DuckDB's writer could write otherwise.
    let cases = [
        (0x0b, "\"\\u000b\""),
        (0x1f, "\"\\u001f\""),
        (0x0a, "\"\\n\""),
        (0x08, "\"\\b\""),
        (0x01, "\"\\u0001\""),
        (0x7f, "\"\u{7f}\""),
        (0x2028, "\"\u{2028}\""),
        (u32::from('/'), "\"/\""),
        (u32::from('"'), "\"\\\"\""),
    ];
    for (code, python) in cases {
        let ours: String = stage.connection().query_row(
            "SELECT rt_json_text(chr(CAST(? AS INTEGER)))",
            [i64::from(code)],
            |row| row.get(0),
        )?;
        assert_eq!(ours, python, "U+{code:04X}");
    }
    let stripped: String = stage.connection().query_row(
        "SELECT rt_strip(chr(12288) || chr(9) || ' 가 나 ' || chr(160) || chr(28))",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(stripped, "가 나");
    Ok(())
}

#[test]
fn each_lot_names_its_source_pnu_or_why_it_has_none() -> anyhow::Result<()> {
    let lots = [
        "12-3", "산 7", "3**", "BL-A3", "가-12", "", "12 - 4", "abc", "0",
    ];
    let items: Vec<Value> = lots
        .iter()
        .map(|jibun| item(jibun, "합성면 가상리"))
        .collect();
    let (_directory, stage, staged, _) = staged_items(&items, 1.0)?;
    assert_eq!((staged.rows, staged.rejected), (9, 0));
    let found = texts(
        &stage,
        "SELECT coalesce(jibun_raw, ''), rt_reason, pnu FROM rt_deals_0 ORDER BY source_line_number",
    )?;
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        found,
        vec![
            vec![some("12-3"), None, some("9999933021100120003")],
            vec![some("산 7"), None, some("9999933021200070000")],
            vec![some("3**"), some("jibun_masked"), None],
            vec![some("BL-A3"), some("block_lot"), None],
            vec![some("가-12"), some("provisional_lot"), None],
            vec![some(""), some("no_jibun"), None],
            vec![some("12 - 4"), None, some("9999933021100120004")],
            vec![some("abc"), some("unparsed"), None],
            vec![some("0"), some("unparsed"), None],
        ]
    );
    Ok(())
}

#[test]
fn a_deal_with_anything_written_in_its_cancel_day_is_cancelled_and_what_gave_no_value_is_counted(
) -> anyhow::Result<()> {
    let with = |cancel_day: &str, amount: &str, day: &str| {
        let mut deal = item("12-3", "합성면 가상리");
        deal["cdealDay"] = json!(cancel_day);
        deal["dealAmount"] = json!(amount);
        deal["dealDay"] = json!(day);
        deal
    };
    let items = [
        with("99.04.30", "50,000", "5"),
        with("해제됨", "40,000", "6"),
        with("", "비공개", "31"),
        with("", "", "7"),
    ];
    let (_directory, stage, staged, _) = staged_items(&items, 1.0)?;
    let found = texts(
        &stage,
        "SELECT CAST(cancelled AS VARCHAR), CAST(cancel_date AS VARCHAR), CAST(deal_date AS VARCHAR) \
         FROM rt_deals_0 ORDER BY source_line_number",
    )?;
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        found,
        vec![
            vec![some("true"), some("1999-04-30"), some("2099-04-05")],
            vec![some("true"), None, some("2099-04-06")],
            // April has no 31st.
            vec![some("false"), None, None],
            vec![some("false"), None, some("2099-04-07")],
        ]
    );
    assert_eq!(staged.cancelled, 2);
    let cells = |written, unread| Cells { written, unread };
    assert_eq!(staged.cells["cancel_date"], cells(2, 1));
    assert_eq!(staged.cells["deal_amount_10k_krw"], cells(3, 1));
    assert_eq!(staged.cells["deal_date"], cells(4, 1));
    assert_eq!(staged.cells["land_area_m2"], cells(4, 0));
    // A column this kind of deal has no cell for is counted as none written.
    assert_eq!(staged.cells["monthly_rent_10k_krw"], cells(0, 0));
    assert!(!staged.cells.contains_key("source_line_number"));
    Ok(())
}

#[test]
fn a_lot_is_placed_on_a_served_parcel_and_the_month_is_compared_with_itself() -> anyhow::Result<()>
{
    let items: Vec<Value> = ["12-3", "산 7", "12-4", "3**", "99-1"]
        .iter()
        .map(|jibun| item(jibun, "합성면 가상리"))
        .collect();
    let (_directory, stage, _, object) = staged_items(&items, 1.0)?;
    let table = contract(TABLE.as_str())?;
    // The served edition holds two of the lots the object names.
    stage.connection().execute_batch(&format!(
        "CREATE TABLE served (pnu VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMPTZ); \
         INSERT INTO served VALUES ('{DONG}100120003', 'edition-a', NULL), ('{DONG}200070000', 'edition-a', NULL), \
           ('{DONG}100120004', 'edition-b', NULL);"
    ))?;
    let read = read_parcels_from(
        &stage,
        "served",
        "edition-a",
        contract(crate::place_identity_stage::PARCEL_TABLE.as_str())?,
        1,
    )?;
    // Four distinct lots have a source PNU; no code changed, so each is asked under itself.
    assert_eq!((read.asked, read.held), (4, 2));
    let linked = place_export(&stage, table, &object, 0, INGESTED)?;
    assert_eq!((linked.rows, linked.pnu), (5, 2));
    let reasons: BTreeMap<&str, u64> = linked
        .unresolved
        .iter()
        .map(|(reason, rows)| (reason.as_str(), *rows))
        .collect();
    assert_eq!(
        reasons,
        BTreeMap::from([("jibun_masked", 1), ("parcel_absent", 2)])
    );
    // Lots: every row but the masked one; two are on no served parcel.
    assert_eq!((linked.lots, linked.unresolved_lots), (4, 2));
    assert!(!link_bound_breached(
        "export",
        linked.lots,
        linked.unresolved_lots,
        0.9
    )?);
    assert!(!link_bound_breached("export", 13, 13, 0.5)?);
    assert!(link_bound_breached("export", 50, 26, 0.5)?);
    let placed = texts(
        &stage,
        "SELECT pnu, place_identity_grade, legal_dong_code, source_snapshot_id, row_state \
         FROM rt_staged WHERE pnu IS NOT NULL ORDER BY pnu",
    )?;
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        placed,
        vec![
            vec![
                some("9999933021100120003"),
                some("code_exact"),
                some(DONG),
                some("20990501T000000Z"),
                None
            ],
            vec![
                some("9999933021200070000"),
                some("code_exact"),
                some(DONG),
                some("20990501T000000Z"),
                None
            ],
        ]
    );
    // No snapshot yet: every row is new, and there is nothing to mark removed.
    let months = std::slice::from_ref(&object);
    read_months(&stage, table, None, months)?;
    let (rows, removed) = month_changes(&stage, table, &object, INGESTED)?;
    assert_eq!((rows, removed), (5, 0));
    let checks = silver_changes::result_checks(&stage, table, "rt_changes")?;
    assert_eq!(
        (checks.rows, checks.duplicate_keys, checks.missing_required),
        (5, 0, 0)
    );
    // A head that holds them, and the same deals under another month and another kind: only this month is
    // read, and nothing of it changed.
    stage.connection().execute_batch(
        "CREATE TABLE head_fixture AS SELECT * FROM rt_changes \
         UNION ALL SELECT * REPLACE ('209812' AS deal_ym) FROM rt_changes \
         UNION ALL SELECT * REPLACE ('another_kind' AS dataset_slug) FROM rt_changes;",
    )?;
    read_months(&stage, table, Some("head_fixture"), months)?;
    let held: i64 = stage
        .connection()
        .query_row("SELECT count(*) FROM rt_head", [], |row| row.get(0))?;
    assert_eq!(held, 5);
    assert_eq!(month_changes(&stage, table, &object, INGESTED)?, (0, 0));
    // A deal the export no longer holds gets a removal marker.
    stage
        .connection()
        .execute_batch("DELETE FROM rt_staged WHERE jibun_masked;")?;
    assert_eq!(month_changes(&stage, table, &object, INGESTED)?, (1, 1));
    Ok(())
}

#[test]
fn an_object_with_too_many_rejected_lines_stages_no_row_and_a_marker() -> anyhow::Result<()> {
    // One item of three is a deal of another month: a third of the lines broken, above the bound. (A deal
    // whose 리 the code list does not hold is that deal's reject alone: api_pages' own tests.)
    let mut foreign = item("5", "합성면 가상리");
    foreign["dealMonth"] = json!(5);
    let items = [
        item("12-3", "합성면 가상리"),
        item("12-4", "합성면 가상리"),
        foreign,
    ];
    let (_directory, stage, staged, _) = staged_items(&items, 0.01)?;
    assert_eq!((staged.rows, staged.rejected), (0, 2));
    assert!(
        staged
            .quarantined
            .as_deref()
            .is_some_and(|reason| reason.starts_with("export_quarantined: ")),
        "{:?}",
        staged.quarantined
    );
    assert!(staged.rejected_reasons.contains("export_quarantined"));
    let rejected = contract(REJECTED_TABLE.as_str())?;
    let checks = silver_changes::result_checks(&stage, rejected, "rt_rejected_0")?;
    assert_eq!(
        (checks.rows, checks.duplicate_keys, checks.missing_required),
        (2, 0, 0)
    );
    let columns = texts(
        &stage,
        "SELECT string_agg(column_name, ',' ORDER BY ordinal_position) FROM information_schema.columns \
         WHERE table_name = 'rt_rejected_0'",
    )?;
    let expected = rejected
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(columns, vec![vec![Some(expected)]]);
    assert_eq!(
        texts(&stage, "SELECT count(*)::VARCHAR FROM rt_deals_0")?,
        vec![vec![Some("0".to_owned())]]
    );
    Ok(())
}

#[test]
fn the_plan_gives_each_object_its_dataset_month_and_landing_time() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let slug = format!("{API_SOURCE_PREFIX}{DATASET}");
    let plan = json!({
        "schema_version": PLAN_SCHEMA,
        "table": TABLE,
        "objects": [
            {"object_key": OBJECT_KEY, "landing": OBJECT_KEY, "source_slug": slug,
             "landed_at": "2099-05-01T09:00:00+09:00", "local_path": "objects/1.gz"},
            {"object_key": OBJECT_KEY.replace("209904", "209903"), "landing": "another", "source_slug": slug,
             "landed_at": "2099-04-30T00:00:00Z", "local_path": "objects/0.gz"},
        ],
    });
    std::fs::write(directory.path().join("plan.json"), plan.to_string())?;
    let source = RtMolitSource::compiled()?;
    let objects = planned_objects(&[directory.path().to_path_buf()], &source)?;
    let read: Vec<(&str, &str, &str)> = objects
        .iter()
        .map(|o| {
            (
                o.month.as_str(),
                o.source_snapshot_id.as_str(),
                o.dataset.as_str(),
            )
        })
        .collect();
    assert_eq!(
        read,
        vec![
            ("209903", "20990430T000000Z", DATASET),
            ("209904", "20990501T000000Z", DATASET),
        ]
    );
    assert!(source.source_slugs().contains(&slug));
    // A bulk export is no object of the Silver plan.
    let bulk = json!({
        "schema_version": PLAN_SCHEMA,
        "table": TABLE,
        "objects": [{"object_key": "bronze/source=rtmolitgokr__real_transaction_land_trade/period=2099-04/x.csv",
                     "landing": "x", "source_slug": "rtmolitgokr__real_transaction_land_trade",
                     "landed_at": "2099-05-01T00:00:00Z", "local_path": "objects/2.csv"}],
    });
    std::fs::write(directory.path().join("plan.json"), bulk.to_string())?;
    assert!(planned_objects(&[directory.path().to_path_buf()], &source).is_err());
    Ok(())
}

#[test]
fn a_masked_lot_whose_legal_dong_was_not_found_is_no_unmasked_lot() -> anyhow::Result<()> {
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE staged (pnu_unresolved_reason VARCHAR, jibun_masked BOOLEAN, pnu VARCHAR, legal_dong_code VARCHAR); \
         INSERT INTO staged VALUES ('legal_dong_not_found', true, NULL, NULL), ('legal_dong_not_found', false, NULL, NULL), \
           ('jibun_masked', true, NULL, '9999933021'), ('parcel_absent', false, NULL, '9999933021'), \
           (NULL, false, '9999933021100120003', '9999933021'), (NULL, NULL, '9999933021100120004', '9999933021')",
    )?;
    let (mut lots, mut unresolved) = (0_i64, 0_i64);
    let mut statement = connection.prepare(&link_counts_sql("staged"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        lots += row.get::<_, i64>(4)?;
        unresolved += row.get::<_, i64>(5)?;
    }
    // The unmasked one whose 법정동 was not found, the absent parcel and the two on a parcel.
    assert_eq!((lots, unresolved), (4, 2));
    Ok(())
}
