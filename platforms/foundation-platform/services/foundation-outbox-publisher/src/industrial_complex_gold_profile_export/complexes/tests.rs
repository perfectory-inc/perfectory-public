//! A complex from its row of the register to the two answers a customer reads it by.

use super::*;
use crate::edition_tables::tests::given;

type Row = JsonMap<String, JsonValue>;

/// A row as the register's table gives it, with `more` of its columns said.
fn row(id: &str, code: &str, more: JsonValue) -> Row {
    let (JsonValue::Object(mut row), JsonValue::Object(more)) = (
        json!({
            "complex_id": id, "official_complex_code": code, "name": "가단지", "kind": "general", "status": "operating",
            "development_stage": null, "kind_raw": "일반", "status_raw": null, "sido_code": null, "sigungu_code": null,
            "sido_name": null, "address_text": null, "management_agency_name": null, "developer_name": null,
            "designated_date": null, "construction_start_date": null, "completion_date": null, "official_area_sqm": null,
            "development_progress_percent": null, "lot_sales_status": null, "lot_sales_status_raw": null,
            "business_period_raw": null, "business_period_start_month": null, "business_period_end_month": null,
            "designation_basis_law_raw": null, "development_method_raw": null, "development_purpose_raw": null,
            "invited_industries_raw": null, "hierarchy_level": null, "parent_official_complex_code": null,
            "parent_method": null, "calculated_area_sqm": null, "parcel_count": 0, "boundary_object_key": null,
            "lon": null, "lat": null, "source_snapshot_id": "register-209001", "iceberg_snapshot_id": "1",
            "published_at_utc": "2090-02-01T00:00:00Z"
        }),
        more,
    ) else {
        unreachable!("both are objects")
    };
    row.extend(more);
    row
}

/// A complex with two parts, and one of which its source says nothing more than it must.
fn rows() -> [Row; 4] {
    [
        row(
            "d0",
            "999980",
            json!({"source_snapshot_id": "register-209002"}),
        ),
        row("c2", "99999A", json!({"hierarchy_level": 2})),
        row(
            "c1",
            "999991",
            json!({"hierarchy_level": 1, "parent_official_complex_code": "999990", "parent_method": "official"}),
        ),
        row(
            "c0",
            "999990",
            json!({
                "development_stage": "site_completed", "status_raw": "조성완료", "sido_code": "99", "sido_name": "가상도",
                "address_text": "가상도 가상시", "official_area_sqm": "1234.56", "hierarchy_level": 0,
                "lon": 127.1232, "lat": 36.1232, "designated_date": "2089-01-02"
            }),
        ),
    ]
}

/// What the notices of the complex say, as their table has it.
fn facts() -> HashMap<String, DocumentFacts> {
    let source = json!({
        "notice_number": "제2090-1호", "notice_title": "가단지 &lt;변경&gt;", "notice_date": "2090-01-02", "notice_sequence": 7
    });
    let JsonValue::Object(kinds) = json!({
        "land_use_area": {
            "source": source, "plan": "land_use_plan", "total_m2": 1234.5,
            "facts": [{"value": {"label": "산업시설용지", "parent": null, "area_m2": 1234.5, "ratio_pct": 100.0}}]
        },
        "industry_page": {"source": source, "newer_unread": {"notice_title": "새 고시", "because": "unread"}}
    }) else {
        unreachable!("it is an object")
    };
    let facts = DocumentFacts {
        table: "gold.industrial_complex_document_fact".to_owned(),
        iceberg_snapshot_id: "7".to_owned(),
        run_id: "20900103T000000Z".to_owned(),
        kinds,
        unnamed_excerpt_count: 0,
    };
    HashMap::from([("999990".to_owned(), facts)])
}

/// `line` with what else `more` says.
fn with(line: &JsonValue, more: JsonValue) -> JsonValue {
    let mut whole = line.clone();
    if let (Some(whole), JsonValue::Object(more)) = (whole.as_object_mut(), more) {
        whole.extend(more);
    }
    whole
}

#[tokio::test]
async fn each_complex_is_its_line_of_the_list_and_its_document() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    leave(&connection, &rows(), &facts())?;
    let edition = given(&connection, vec![table("", vec!["gold.profile"])], None).await?;
    assert_eq!(
        edition.rows(COMPLEX, &["key"]).await?,
        ["c0", "c1", "c2", "d0"],
        "a line each, by its id"
    );
    let texts = |column| edition.rows(COMPLEX, column);
    let of = |texts: Vec<String>| {
        let texts = texts.iter().map(|text| serde_json::from_str(text));
        texts.collect::<Result<Vec<JsonValue>, _>>()
    };
    let lines = of(texts(&["summary"]).await?)?;
    let line = json!({
        "complex_id": "c0", "official_complex_code": "999990", "name": "가단지", "kind": "general",
        "development_stage": "site_completed", "sido_code": "99", "sido_name": "가상도", "sigungu_code": null,
        "address_text": "가상도 가상시", "lon": 127.1232, "lat": 36.1232, "official_area_sqm": "1234.56",
        "lot_sales_status": null, "hierarchy_level": 0, "parent_official_complex_code": null, "part_complex_ids": ["c1", "c2"]
    });
    assert_eq!(lines[0], line);
    assert_eq!(lines[1]["part_complex_ids"], json!([]), "a part has none");
    assert_eq!(lines[3]["part_complex_ids"], json!([]));

    let documents = of(texts(&["document"]).await?)?;
    let notice = json!({
        "notice_number": "제2090-1호", "notice_title": "가단지 <변경>", "notice_date": "2090-01-02",
        "url": "https://www.industryland.or.kr/il/danref/det/7"
    });
    let newer = json!({
        "notice_number": null, "notice_title": "새 고시", "notice_date": null, "url": null, "because": "unread"
    });
    let unsaid = json!({
        "kind_raw": "일반", "status_raw": null, "development_progress_percent": null, "lot_sales_status_raw": null,
        "management_agency_name": null, "developer_name": null, "designated_date": null, "construction_start_date": null,
        "completion_date": null, "business_period_raw": null, "business_period_start_month": null,
        "business_period_end_month": null, "designation_basis_law_raw": null, "development_method_raw": null,
        "development_purpose_raw": null, "invited_industries_raw": null, "parent_method": null, "document_facts": null
    });
    let said = json!({
        "status_raw": "조성완료", "designated_date": "2089-01-02",
        "document_facts": {
            "land_use": {
                "notice": notice, "newer_unread_notice": null, "standing": "official", "plan": "land_use_plan",
                "total_m2": 1234.5, "register": null, "excerpt": null,
                "rows": [{"label": "산업시설용지", "parent": null, "area_m2": 1234.5, "ratio_pct": 100.0}]
            },
            "management_zones": null,
            "industries": {"notice": notice, "newer_unread_notice": newer, "excerpt": null}
        }
    });
    assert_eq!(documents[0], with(&with(&line, unsaid.clone()), said));
    assert_eq!(
        documents[3],
        with(&lines[3], unsaid),
        "what is unsaid is null"
    );

    let fact = edition.fact(COMPLEX).await?;
    assert_eq!(fact.section.sources, [SOURCE]);
    let as_of: Vec<_> = fact.built.values().flat_map(|built| &built.as_of).collect();
    assert_eq!(as_of, [(&SOURCE.to_owned(), &"2090-02".to_owned())]);
    Ok(())
}

/// Else every night's build of the register would be told as a change of every complex.
#[test]
fn what_a_build_writes_afresh_changes_nothing_that_is_told() -> anyhow::Result<()> {
    let told = |rows: &[Row]| -> anyhow::Result<String> {
        let connection = Connection::open_in_memory()?;
        leave(&connection, rows, &facts())?;
        let all = "SELECT string_agg(summary || document, ',' ORDER BY key) FROM complexes";
        Ok(connection.query_row(all, [], |row| row.get(0))?)
    };
    let mut again = rows();
    for row in &mut again {
        row.insert("iceberg_snapshot_id".to_owned(), json!("2"));
        row.insert("published_at_utc".to_owned(), json!("2090-02-02T00:00:00Z"));
    }
    assert_eq!(told(&rows())?, told(&again)?);
    Ok(())
}

#[test]
fn a_complex_without_a_name_is_refused_by_its_id() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let unnamed = [row("c0", "999990", json!({"name": null}))];
    let refused = leave(&connection, &unnamed, &HashMap::new());
    let refused = format!("{:#}", refused.expect_err("it has no name"));
    assert!(refused.contains("complex c0"), "{refused}");
    Ok(())
}
