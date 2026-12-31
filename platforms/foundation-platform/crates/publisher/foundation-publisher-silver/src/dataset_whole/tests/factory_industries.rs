//! A factory takes the industry its company reports at the same place, whichever of the place's numbers either register
//! wrote, or in the same 시군구 when the name there is one business's and nothing says it may be another's; never a
//! namesake's.

use duckdb::Connection;

use super::{empty_inputs, fill, folder, STAMP};
use crate::{
    input_source::Source,
    place_door::{test_codes, test_places},
};

const FOLDER: &str = "national/factory-industries";

fn loaded() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    empty_inputs(&connection, folder(FOLDER)?)?;
    connection.execute_batch(&test_places(&[
        ("P-1", "99999101", &["9999910100100010000"]),
        ("P-2", "99999101", &["9999910100100020000"]),
        (
            "P-3",
            "99999101",
            &["9999910100100030000", "9999910200100030000"],
        ),
    ]))?;
    connection.execute_batch(&test_codes(&[("9999900000", &["9999600000"])]))?;
    let rows = [
        (
            "silver.legal_dong_code",
            "SELECT *, DATE '2099-01-01' AS snapshot_date, 'r' AS source_record_id, \
               TIMESTAMP '2099-01-01' AS ingested_at_utc \
             FROM (VALUES ('9999900000', '가상도 하나시', '존재'), ('9999700000', '가상도 두리시', '존재'), \
               ('9999910100', '가상도 하나시 둘동', '존재'), ('9999600000', '가상도 옛시', '폐지'), \
               ('9899900000', '가상북도 세시', '존재')) t(region_cd, full_name, status)",
        ),
        (
            "silver.registered_factory",
            "SELECT *, 's' AS source_snapshot_id, 'r' AS source_record_id, \
               row_number() OVER () AS source_line_number, TIMESTAMP '2099-01-01' AS ingested_at_utc \
             FROM (VALUES \
               ('가나공업(주)', '가상국가산업단지', '가상도 하나시 둘동 1', '9999910100100010000'), \
               ('가나공업(주)', NULL, '가상도 하나시 둘동 1', '9999910100100010000'), \
               ('다라산업', NULL, '가상도 하나시 가상로 12번길 3', NULL), \
               ('마바정밀', NULL, '가상도 하나시 둘동 2', '9999910100100020000'), \
               ('머처정공', NULL, '가상도 하나시 하늘로 5', '9999910100100010000'), \
               ('머처정공', NULL, '가상도 하나시 둘동 1', '9999910100100010000'), \
               ('사아테크', NULL, '가상도 하나시 산단로 5 (둘동)', '9999910100100020000'), \
               ('아자공업', NULL, '가상도 하나시 둘동 3', '9999910100100030000'), \
               ('아자공업', NULL, '가상도 하나시 옛동 3', '9999910200100030000'), \
               ('처커식품', NULL, '가상도 하나시 둘동 4', '9999910100100040000'), \
               ('자차기계', NULL, '가상도 하나시 산단로 7', NULL), \
               ('카타금속', NULL, '가상도 하나시 산단로 8', NULL), \
               ('파하화학', NULL, '가북 세시 나래길 1', NULL), \
               ('거너식품', NULL, '가상도 옛시 다래길 1', NULL), \
               ('너더기계', NULL, '가상도 하나시 산단로 9', NULL), \
               ('더러목재', NULL, NULL, NULL)) \
               t(company_name, complex_name, factory_address_raw, pnu)",
        ),
        (
            "silver.employment_insurance_workplace",
            "SELECT *, 's' AS source_snapshot_id, 'r' AS source_record_id, \
               row_number() OVER ()::INTEGER AS source_line_number, TIMESTAMP '2099-01-01' AS ingested_at_utc \
             FROM (VALUES \
               ('주식회사 가나공업', '가상도 하나시 다른로 9', '25922', 9, 3, 1, '9999910100100010000'), \
               ('(주)가나공업', '가상도 하나시 다른로 9', '29293', 5, 20, 1, '9999910100100010000'), \
               ('가나공업', '가상도 두리시 먼길 1', '46109', 900, 900, 1, NULL), \
               ('다라산업', '가상도 하나시 가상로 12번길 3', '22299', 4, NULL, 2, NULL), \
               ('마바정밀', '가상도 하나시 딴길 1', '29294', 7, 7, 3, NULL), \
               ('머처정공', '가상도 하나시 하늘로 5', '25111', 2, 2, 15, NULL), \
               ('머처정공', '가상도 하나시 먼길 7', '46109', 1, 1, 16, NULL), \
               ('사아테크', '가상도 하나시 산단로 50', '26221', 1, 1, 4, NULL), \
               ('사아테크', '가상도 두리시 먼길 2', '46109', 1, 1, 5, NULL), \
               ('아자공업', '가상도 하나시 옛길 3', '28111', 2, 2, 10, '9999910200100030000'), \
               ('아자공업', '가상도 두리시 먼길 5', '46109', 1, 1, 11, NULL), \
               ('처커식품', '가상도 하나시 딴길 4', '10799', 3, 3, 12, '9999910100100040000'), \
               ('처커식품', '가상도 하나시 먼길 6', '46109', 1, 1, 13, NULL), \
               ('자차기계', '가상도 하나시 딴길 2', '29271', 1, 1, 6, NULL), \
               ('자차기계', '가상도 두리시 먼길 3', '46109', 1, 1, 7, NULL), \
               ('카타금속', '가상도 하나시 산단로 80', '24111', 1, 1, NULL, NULL), \
               ('카타금속', '가상도 하나시 산단로 81', '46109', 1, 1, NULL, NULL), \
               ('파하화학', '가상북도 세시 나래길 1', '20423', 1, 1, 8, NULL), \
               ('거너식품', '가상도 하나시 다래길 1', '10111', 1, 1, 9, NULL), \
               ('너더기계(주)(둘동공장)', '가상도 하나시 산단로 9', '29271', 1, 1, 14, NULL)) \
               t(company_name, workplace_address_raw, industry_code, employment_worker_count, \
                 accident_worker_count, business_first_line, pnu)",
        ),
    ];
    for (table, rows) in rows {
        fill(&connection, table, rows)?;
    }
    Ok(connection)
}

#[test]
fn a_factory_takes_its_own_companys_industry_and_no_namesakes() -> anyhow::Result<()> {
    let connection = loaded()?;
    folder(FOLDER)?.build_from(&connection, &Source::Local, "1/2/3/4/5/6", STAMP)?;
    let rows: Vec<String> = connection
        .prepare(
            "SELECT concat_ws(' | ', company_name, coalesce(place_id, '-'), coalesce(legal_dong_code, '-'), in_complex, \
               factory_count, industry_codes_json, coalesce(industry_basis, '-'), coalesce(worker_count::VARCHAR, '-')) \
             FROM built ORDER BY company_name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            // Every industry reported at its parcel, and not the wholesale office's of the same name elsewhere.
            "가나공업(주) | P-1 | 9999910100 | true | 2 | [\"25922\",\"29293\"] | same_place | 20",
            // The register names a 시군구 that is no more: the one it became.
            "거너식품 | - | 9999900000 | false | 1 | [\"10111\"] | same_place | 1",
            // The insurance says which plant of the company a workplace is.
            "너더기계 | - | 9999900000 | false | 1 | [\"29271\"] | same_place | 1",
            "다라산업 | - | 9999900000 | false | 1 | [\"22299\"] | same_place | 4",
            "더러목재 | - | - | false | 1 | [] | - | -",
            "마바정밀 | P-2 | 9999910100 | false | 1 | [\"29294\"] | one_business_in_country | 7",
            // The register wrote it twice, by its road and by its lot: the road is what the insurance has too.
            "머처정공 | P-1 | 9999910100 | false | 2 | [\"25111\"] | same_place | 2",
            "사아테크 | P-2 | 9999910100 | false | 1 | [\"26221\"] | same_dong_or_road | 1",
            // One factory of one place: both registers wrote it under the number the place had before.
            "아자공업 | P-3 | 9999910100 | false | 2 | [\"28111\"] | same_place | 2",
            // One business of the name in the 시군구, another elsewhere, and neither its dong nor its road.
            "자차기계 | - | 9999900000 | false | 1 | [] | - | -",
            // A number no place holds: no place, the 동 the number names, and the lot of the workplace under the same one.
            "처커식품 | - | 9999910100 | false | 1 | [\"10799\"] | same_place | 3",
            // Two businesses of the name on its road.
            "카타금속 | - | 9999900000 | false | 1 | [] | - | -",
            // 가북 is 가상북도.
            "파하화학 | - | 9899900000 | false | 1 | [\"20423\"] | same_place | 1",
        ]
    );
    Ok(())
}
