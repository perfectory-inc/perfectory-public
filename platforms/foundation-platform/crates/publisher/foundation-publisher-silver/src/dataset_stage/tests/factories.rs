//! The registered-factory kind's rules on synthetic inputs (PNUs under `99999`, editions in 2099):
//! the newest edition only, factories by name, a repeat once, blanks null, a place's former number, a number under
//! another code of its 동, a number no place holds and an unplaced row left out, the bytes, the bound, and the partial
//! diff.

use duckdb::Connection;
use sha2::{Digest, Sha256};

use crate::{
    dataset_stage::DatasetStage,
    kind_versions_stage::{
        account_for_test, changed_for_test, partial_for_test, read_for_test, KindVersionsStage,
    },
    place_door::{test_codes, test_places},
};

const EDITION: &str = "synthetic__parcel-209906";
const SITE_PNU: &str = "9999910100100010000";
const MOVED_PNU: &str = "9999910300100010000";
const NEWEST: &str = "20991231";

/// The stage of the folder these rules are the documents of.
fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/factories")
}

/// The factories a document lists.
const RECORD_BOUND: u32 = 50;

/// One factory row: edition, loaded at, then the PNU, 회사명, 단지명, 생산품 and why it stands on the parcel
/// as SQL literals.
type Factory<'a> = [&'a str; 7];

fn factory(line: usize, row: Factory<'_>) -> String {
    let [edition, ingested, pnu, company, complex, products, basis] = row;
    format!(
        "({pnu}, {company}, {complex}, {products}, {basis}, 'synthetic:bronze/{edition}.zip', {line}, \
         '{edition}', TIMESTAMP '{ingested}')"
    )
}

/// The factories, and the two standing places: the site and one a reorganization renumbered.
fn load(connection: &Connection, factories: &[Factory<'_>]) -> anyhow::Result<()> {
    list(connection, factories)?;
    stand(connection, &[SITE_PNU])
}

fn list(connection: &Connection, factories: &[Factory<'_>]) -> anyhow::Result<()> {
    let rows = factories
        .iter()
        .enumerate()
        .map(|(line, row)| factory(line + 1, *row))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE silver_registered_factory (pnu VARCHAR, company_name VARCHAR, \
           complex_name VARCHAR, products VARCHAR, pnu_basis VARCHAR, source_record_id VARCHAR, source_line_number INTEGER, \
           source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP); \
         INSERT INTO silver_registered_factory VALUES {rows};"
    ))?;
    Ok(())
}

/// The site under the numbers `site`, its current one first, beside the renumbered place.
fn stand(connection: &Connection, site: &[&str]) -> anyhow::Result<()> {
    connection.execute_batch(&test_places(&[
        ("P-SITE", "9999910100", site),
        ("P-MOVED", "9999910200", &[MOVED_PNU, "9999910200100010000"]),
    ]))?;
    Ok(())
}

fn factories() -> Vec<Factory<'static>> {
    let site = "'9999910100100010000'";
    vec![
        [
            NEWEST,
            "2099-12-31",
            site,
            "'나공업'",
            "' 제1단지 '",
            "'부품'",
            "'road_address_representative'",
        ],
        [
            NEWEST,
            "2099-12-31",
            site,
            "'가정밀'",
            "''",
            "'금형'",
            "'road_address_representative'",
        ],
        // The same factory listed twice (its own 순번): one factory, the lot its own by one of them.
        [
            NEWEST,
            "2099-12-31",
            site,
            "'가정밀'",
            "''",
            "' 금형'",
            "'road_address'",
        ],
        // Under the number the moved place had before a reorganization.
        [
            NEWEST,
            "2099-12-31",
            "'9999910200100010000'",
            "' 다산업 '",
            "NULL",
            "'x'",
            "'road_address'",
        ],
        // A number no standing place holds, and a row the address placed nowhere.
        [
            NEWEST,
            "2099-12-31",
            "'9999910100100020000'",
            "'라'",
            "NULL",
            "NULL",
            "'road_address'",
        ],
        [NEWEST, "2099-12-31", "NULL", "'마'", "NULL", "NULL", "NULL"],
        // An older 기준일 loaded later is not the newest edition.
        [
            "20990630",
            "2100-01-01",
            site,
            "'바'",
            "NULL",
            "NULL",
            "'road_address'",
        ],
    ]
}

/// A built row: place id, the 동 it was born under, the number it shows, document, total, digest.
type Built = (String, String, String, String, i64, String);

fn built(connection: &Connection) -> anyhow::Result<Vec<Built>> {
    Ok(connection
        .prepare(
            "SELECT place_id, place_unit, pnu, factories_json, factory_total, row_digest FROM built ORDER BY pnu",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

fn build(connection: &Connection, all: bool) -> anyhow::Result<()> {
    folder()?.build(
        connection,
        all,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )
}

#[test]
fn a_document_is_its_place_s_factories_by_name_with_blanks_null() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &factories())?;
    let read = read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(read.served_parcels, 2);
    build(&connection, true)?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    let rows = built(&connection)?;
    let site = "{\"records\":[{\"company_name\":\"가정밀\",\"complex_name\":null,\"products\":\"금형\",\"representative_lot\":false},\
                {\"company_name\":\"나공업\",\"complex_name\":\"제1단지\",\"products\":\"부품\",\"representative_lot\":true}]}";
    let moved = "{\"records\":[{\"company_name\":\"다산업\",\"complex_name\":null,\"products\":\"x\",\"representative_lot\":false}]}";
    // The renumbered place keeps its id and its birth 동; the number it shows is its current one.
    let mut expected = Vec::new();
    for (place, unit, pnu, document, total) in [
        ("P-SITE", "9999910100", SITE_PNU, site, 2),
        ("P-MOVED", "9999910200", MOVED_PNU, moved, 1),
    ] {
        let content = format!(
            "{{\"factories_json\":{},\"factory_total\":{total},\"place_id\":\"{place}\",\"pnu\":\"{pnu}\",\
             \"place_unit\":\"{unit}\"}}",
            serde_json::to_string(document)?
        );
        expected.push((
            place.to_owned(),
            unit.to_owned(),
            pnu.to_owned(),
            document.to_owned(),
            total,
            format!("{:x}", Sha256::digest(content.as_bytes())),
        ));
    }
    assert_eq!(rows, expected);
    // The lane's `spark_held_test`: exactly the registered schema's fields, as
    // the deleted Spark job's test held it.
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../contracts/schema-registry/parcel_factories_by_pnu/1/2.schema.json"
    ))?;
    let (mut recorded, mut written) = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    crate::dataset_stage::tests::schema_paths(
        &schema["properties"]["factories"],
        "factories",
        &mut recorded,
    );
    crate::dataset_stage::tests::json_paths(
        &serde_json::from_str(site)?,
        "factories",
        &mut written,
    );
    assert_eq!(written, recorded);
    Ok(())
}

/// The registry knows the numbers of its own editions. A row under a code its 동 had before the first of them, or took
/// after the last, lies on the lot of the same other nine digits, where every change took the 동 whole and the
/// registry has that lot.
#[test]
fn a_number_under_another_code_of_its_dong_is_the_same_lot_s() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let listed = [
        // Under the code before the one in force, and the one before that.
        ("'9999930100100010000'", "'가'"),
        ("'9999940100100010000'", "'나'"),
        // Under the code the 동 took after the registry's last edition.
        ("'9999910700100010000'", "'다'"),
        // A number a place has held is that place's.
        ("'9999930100100030000'", "'라'"),
        // The registry has no such lot, and of two 동 made into one each had a lot of the number.
        ("'9999930100100020000'", "'마'"),
        ("'9999950100100010000'", "'바'"),
    ]
    .map(|(pnu, name)| {
        [
            NEWEST,
            "2099-12-31",
            pnu,
            name,
            "NULL",
            "NULL",
            "'road_address'",
        ]
    });
    list(&connection, &listed)?;
    connection.execute_batch(&test_places(&[
        ("P-SITE", "9999910100", &[SITE_PNU]),
        ("P-LATER", "9999910600", &["9999910600100010000"]),
        ("P-HELD", "9999930100", &["9999930100100030000"]),
        ("P-SAME-LOT", "9999910100", &["9999910100100030000"]),
        ("P-JOINED", "9999910300", &["9999910300100010000"]),
    ]))?;
    let factories_of = || -> anyhow::Result<Vec<(String, String)>> {
        Ok(connection
            .prepare(
                "SELECT place_id, array_to_string(\
                   json_extract_string(factories_json, '$.records[*].company_name'), ' ') \
                 FROM built ORDER BY place_id",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?)
    };
    let of = |place: &str, names: &str| (place.to_owned(), names.to_owned());
    read_for_test(folder()?, &connection, EDITION, "_old")?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    build(&connection, true)?;
    assert_eq!(factories_of()?, [of("P-HELD", "라")]);
    // The codes come to be known: the two places they give a factory are all that is built again.
    connection.execute_batch(&test_codes(&[
        ("9999910100", &["9999930100", "9999940100"]),
        ("9999910700", &["9999910600"]),
        ("9999910300", &["9999950100"]),
        ("9999910300", &["9999950200"]),
    ]))?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(folder()?, &connection)?, 2);
    // '마' and '바' are in no document. Under the 동's oldest code, lot 3 is two places'.
    assert_eq!(
        account_for_test(folder()?, &connection)?,
        serde_json::json!({
            "rows": {"factories": {"written": 6, "unplaced": 2}}, "numbers_of_two_places": 1
        })
    );
    build(&connection, true)?;
    assert_eq!(
        factories_of()?,
        [
            of("P-HELD", "라"),
            of("P-LATER", "다"),
            of("P-SITE", "가 나")
        ]
    );
    // A row that is gone names its place by the number it was written under, which nothing else holds.
    let left: Vec<_> = listed
        .iter()
        .copied()
        .filter(|row| row[3] != "'나'")
        .collect();
    let (_, places) = partial_for_test(
        folder()?,
        &connection,
        EDITION,
        &["silver.registered_factory"],
        &|| list(&connection, &listed),
        &|| list(&connection, &left),
    )?;
    assert_eq!(places, 1);
    build(&connection, false)?;
    assert_eq!(factories_of()?, [of("P-SITE", "가")]);
    Ok(())
}

#[test]
fn places_whose_numbers_are_of_another_release_are_refused() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &factories())?;
    connection.execute_batch(&format!(
        "DELETE FROM gold_place_number WHERE pnu = '{SITE_PNU}';"
    ))?;
    assert!(read_for_test(folder()?, &connection, EDITION, "").is_err());
    Ok(())
}

#[test]
fn a_parcel_keeps_the_first_factories_by_name_up_to_the_bound_and_counts_all() -> anyhow::Result<()>
{
    let connection = Connection::open_in_memory()?;
    let names: Vec<String> = (0..RECORD_BOUND + 4)
        .rev()
        .map(|n| format!("'공장{n:03}'"))
        .collect();
    let many: Vec<_> = names
        .iter()
        .map(|name| {
            [
                NEWEST,
                "2099-12-31",
                "'9999910100100010000'",
                name.as_str(),
                "NULL",
                "NULL",
                "'road_address'",
            ]
        })
        .collect();
    load(&connection, &many)?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    build(&connection, true)?;
    let rows = built(&connection)?;
    let document: serde_json::Value = serde_json::from_str(&rows[0].3)?;
    let written: Vec<&str> = document["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| record["company_name"].as_str())
        .collect();
    assert_eq!(
        (written.len(), rows[0].4),
        (RECORD_BOUND as usize, i64::from(RECORD_BOUND + 4))
    );
    assert!(written.is_sorted());
    assert_eq!(written[0], "공장000");
    Ok(())
}

#[test]
fn a_partial_run_builds_the_places_whose_factories_or_number_changed() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &factories())?;
    read_for_test(folder()?, &connection, EDITION, "_old")?;
    // Nothing changed: no place to rebuild.
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(folder()?, &connection)?, 0);
    // The site's number changed: the same place under the new one, its document as it was.
    stand(&connection, &["9999910400100010000", SITE_PNU])?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(folder()?, &connection)?, 1);
    build(&connection, false)?;
    let rows = built(&connection)?;
    assert_eq!(rows.len(), 1);
    let (place, unit, pnu, _, total, _) = &rows[0];
    assert_eq!(
        (place.as_str(), unit.as_str(), pnu.as_str(), *total),
        ("P-SITE", "9999910100", "9999910400100010000", 2)
    );
    // A new edition where the renumbered place's factory left. An edition names every place either one holds, and
    // only the site still has a document.
    let newer: Vec<_> = factories()
        .into_iter()
        .filter(|row| row[0] == NEWEST && row[3] != "' 다산업 '")
        .map(|[_, _, pnu, company, complex, products, basis]| {
            [
                "20991232",
                "2100-01-02",
                pnu,
                company,
                complex,
                products,
                basis,
            ]
        })
        .collect();
    load(&connection, &newer)?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(folder()?, &connection)?, 2);
    build(&connection, false)?;
    let rows = built(&connection)?;
    let places: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(places, ["P-SITE"]);
    Ok(())
}

/// The contract's SQL rendering of the newest edition picks the rows its row twin picks
/// (`newest_edition_rows`), per group, with a filter that restricts rows only after the choice.
#[test]
fn the_newest_edition_sql_picks_the_rows_the_row_rule_picks() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &factories())?;
    let contract = lakehouse_domain::SILVER_REGISTERED_FACTORY;
    let rows: Vec<serde_json::Map<String, serde_json::Value>> = connection
        .prepare(
            "SELECT source_snapshot_id, strftime(ingested_at_utc, '%Y-%m-%dT%H:%M:%SZ'), \
             coalesce(company_name, '') FROM silver_registered_factory",
        )?
        .query_map([], |row| {
            let (edition, at, name): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
            Ok(serde_json::json!({"source_snapshot_id": edition, "ingested_at_utc": at, "company_name": name}))
        })?
        .map(
            |row| -> anyhow::Result<serde_json::Map<String, serde_json::Value>> {
                Ok(row?.as_object().cloned().unwrap_or_default())
            },
        )
        .collect::<anyhow::Result<_>>()?;
    let mut expected: Vec<String> = contract
        .newest_edition_rows(&rows)?
        .iter()
        .map(|row| row["company_name"].as_str().unwrap_or_default().to_owned())
        .collect();
    expected.sort();
    let sql = contract
        .newest_edition_sql(
            "silver_registered_factory",
            &["coalesce(company_name, '') AS company_name"],
            "TRUE",
        )
        .ok_or_else(|| anyhow::anyhow!("the factory file is read by its newest edition"))?;
    let mut picked: Vec<String> = connection
        .prepare(&format!("SELECT company_name FROM ({sql}) ORDER BY 1"))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    picked.sort();
    assert_eq!(picked, expected);
    assert!(!picked.contains(&"바".to_owned()));
    // A filter no row of the newest edition passes reads nothing; it never falls back to an older one.
    let filtered = contract
        .newest_edition_sql(
            "silver_registered_factory",
            &["company_name"],
            "company_name = '바'",
        )
        .ok_or_else(|| anyhow::anyhow!("the factory file is read by its newest edition"))?;
    let count: i64 =
        connection.query_row(&format!("SELECT count(*) FROM ({filtered})"), [], |row| {
            row.get(0)
        })?;
    assert_eq!(count, 0);
    Ok(())
}

/// Each group reads its own newest edition (a court-auction table holds its editions per case).
#[test]
fn each_group_reads_its_own_newest_edition() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE silver_court_auction_item_schedule (court_office_code VARCHAR, case_no VARCHAR, \
           property_seq VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMPTZ); \
         INSERT INTO silver_court_auction_item_schedule VALUES \
           ('c', '1', '1', '2099-01-01', '2099-01-01T00:00:00Z'), \
           ('c', '1', '1', '2099-01-02', '2099-01-02T00:00:00Z'), \
           ('c', '2', '1', '2099-01-01', '2099-01-01T00:00:00Z'), \
           ('c', '2', '1', '2099-01-01', '2099-01-03T00:00:00Z');",
    )?;
    let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        "silver.court_auction_item_schedule",
    )
    .ok_or_else(|| anyhow::anyhow!("the schedule table has a contract"))?;
    let sql = contract
        .newest_edition_sql(
            "silver_court_auction_item_schedule",
            &["case_no", "source_snapshot_id"],
            "TRUE",
        )
        .ok_or_else(|| anyhow::anyhow!("the schedule is read by its newest edition per case"))?;
    let picked: Vec<(String, String)> = connection
        .prepare(&format!("SELECT * FROM ({sql}) ORDER BY 1"))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    // Each case its own newest edition, an edition loaded twice read once (its newest load).
    assert_eq!(
        picked,
        [
            ("1".to_owned(), "2099-01-02".to_owned()),
            ("2".to_owned(), "2099-01-01".to_owned())
        ]
    );
    Ok(())
}
