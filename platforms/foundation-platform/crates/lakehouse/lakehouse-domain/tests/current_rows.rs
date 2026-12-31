//! The current rows of a versioned table are defined once: the SQL
//! the contract artifact carries and the rule applied to scanned rows give the same answer.
//!
//! The cases both renderings must pick alike are a fixture the artifact test reads
//! (`lakehouse_contract_artifact.rs`, beside the artifact that carries the SQL).
//!
//! The incident: on 2026-10-16 `silver.industrial_complex` was read with no current-row rule and
//! every complex came back three times (4,326 rows), which stopped the boundary release. A reader
//! that picks the newest row by hand is the same defect waiting for its table.

use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, CurrentRowsError, LakehouseTableContract,
    CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE, GOLD_COMPLEX_DOCUMENT_FACTS,
    SILVER_INDUSTRIAL_COMPLEXES, SILVER_LEGAL_DONG_CODE_CURRENT,
};
use serde_json::{json, Map, Value};

fn rows(values: &[Value]) -> Vec<Map<String, Value>> {
    values
        .iter()
        .map(|value| value.as_object().cloned().unwrap_or_default())
        .collect()
}

fn picked(contract: &LakehouseTableContract, rows: &[Map<String, Value>]) -> Vec<String> {
    let mut picked: Vec<String> = contract
        .current_rows(rows)
        .unwrap_or_default()
        .into_iter()
        .map(|row| Value::Object(row.clone()).to_string())
        .collect();
    picked.sort();
    picked
}

#[test]
fn two_rows_of_a_key_tied_on_the_order_are_refused() {
    let fact = |code: &str, run: &str| json!({"official_complex_code": code, "run_id": run});
    let tied = rows(&[fact("99999", "run-2"), fact("99999", "run-2")]);
    assert_eq!(
        GOLD_COMPLEX_DOCUMENT_FACTS.current_rows(&tied),
        Err(CurrentRowsError::Tied {
            table: "gold.industrial_complex_document_fact",
            key: vec!["99999".to_owned()],
        })
    );
    let ordered = rows(&[
        fact("99999", "run-1"),
        fact("99999", "run-2"),
        fact("99998", "run-1"),
    ]);
    assert_eq!(
        picked(&GOLD_COMPLEX_DOCUMENT_FACTS, &ordered),
        vec![
            fact("99998", "run-1").to_string(),
            fact("99999", "run-2").to_string()
        ]
    );
}

#[test]
fn a_number_order_compares_as_numbers_and_mixed_values_have_no_order() {
    // A contract of this test's own: the order column is a commit sequence,
    // where text order would put 10 before 9.
    let mut contract = GOLD_COMPLEX_DOCUMENT_FACTS;
    contract.row_versions = lakehouse_domain::LakehouseRowVersions::LatestPerKey(
        lakehouse_domain::LakehouseCurrentRowLatest {
            key: &["official_complex_code"],
            newest_first: &["version_seq"],
            removal_column: Some("row_state"),
            not_content: &[],
            keep_ties: false,
        },
    );
    let version = |seq: Value| json!({"official_complex_code": "99999", "version_seq": seq});
    let numbered = rows(&[version(json!(9)), version(json!(10))]);
    assert_eq!(
        picked(&contract, &numbered),
        vec![version(json!(10)).to_string()]
    );
    let mixed = rows(&[version(json!(9)), version(json!("10"))]);
    assert_eq!(
        contract.current_rows(&mixed),
        Err(CurrentRowsError::Unordered {
            table: "gold.industrial_complex_document_fact",
            column: "version_seq",
        })
    );
}

/// The rows as of a version are the current-rows rule over the versions at or before it, cut
/// before the rank: one template, not a second one.
#[test]
fn the_rows_as_of_a_version_are_the_current_rows_of_the_versions_up_to_it() {
    let price = lakehouse_domain::SILVER_BUILDING_REGISTER_APARTMENT_PRICE;
    let expected = price
        .current_rows_sql_template()
        .unwrap_or_default()
        .replace(CURRENT_ROWS_COLUMNS, "mgmt_key, price_won")
        .replace(
            CURRENT_ROWS_SOURCE,
            "(SELECT * FROM t WHERE vintage <= '209911')",
        )
        .replace(CURRENT_ROWS_FILTER, "TRUE");
    assert_eq!(
        price.rows_as_of_sql("t", &["mgmt_key", "price_won"], "209911"),
        Some(expected)
    );
    // A quote in the version cannot end the literal.
    assert!(price
        .rows_as_of_sql("t", &["mgmt_key"], "2099'")
        .is_some_and(|sql| sql.contains("vintage <= '2099'''")));
    assert_eq!(
        SILVER_LEGAL_DONG_CODE_CURRENT.rows_as_of_sql("t", &["code"], "1"),
        None
    );
}

#[test]
fn a_table_without_versions_or_with_a_predicate_is_refused_not_guessed() {
    assert_eq!(
        SILVER_LEGAL_DONG_CODE_CURRENT.current_rows(&[]),
        Err(CurrentRowsError::NotVersioned(
            "silver.legal_dong_code_current"
        ))
    );
    assert_eq!(
        SILVER_LEGAL_DONG_CODE_CURRENT.current_rows_sql_template(),
        None
    );
    // `valid_to_utc IS NULL` is SQL: decoded rows cannot apply it, the SQL rendering does.
    assert_eq!(
        SILVER_INDUSTRIAL_COMPLEXES.current_rows(&[]),
        Err(CurrentRowsError::Predicate("silver.industrial_complex"))
    );
    let sql = SILVER_INDUSTRIAL_COMPLEXES
        .current_rows_sql_template()
        .unwrap_or_default();
    assert!(sql.contains("AND (valid_to_utc IS NULL)"), "{sql}");
}

#[test]
fn every_versioned_table_renders_one_query_with_the_three_slots() {
    let mut rendered = 0;
    for contract in industrial_complex_lakehouse_contracts() {
        let Some(latest) = contract.current_row_latest() else {
            assert_eq!(contract.current_rows_sql_template(), None);
            continue;
        };
        rendered += 1;
        let sql = contract.current_rows_sql_template().unwrap_or_default();
        for slot in [
            CURRENT_ROWS_COLUMNS,
            CURRENT_ROWS_SOURCE,
            CURRENT_ROWS_FILTER,
        ] {
            assert_eq!(
                sql.matches(slot).count(),
                1,
                "{}: {sql}",
                contract.table_name
            );
        }
        assert!(
            sql.contains(&format!("PARTITION BY {}", latest.key.join(", "))),
            "{}: {sql}",
            contract.table_name
        );
        // The removal marker is dropped after the newest row is chosen, never before: a filter
        // inside would make the row a marker removed look current again.
        if let Some(removal) = latest.removal_column {
            let (inner, outer) = sql
                .split_once("WHERE foundation_current_rank = 1")
                .unwrap_or_default();
            assert!(
                !inner.contains("'removed'"),
                "{}: {sql}",
                contract.table_name
            );
            assert!(
                outer.contains(&format!("{removal} <> 'removed'")),
                "{}: {sql}",
                contract.table_name
            );
        }
        // Without a predicate the text is the one the Trino readers already ran.
        if contract.current_row_predicate.is_none() {
            assert_eq!(
                latest.current_rows_sql("t", &["a"], "TRUE"),
                sql.replace(CURRENT_ROWS_COLUMNS, "a")
                    .replace(CURRENT_ROWS_SOURCE, "t")
                    .replace(CURRENT_ROWS_FILTER, "TRUE")
            );
        }
    }
    assert!(rendered > 0, "no contract keeps versions per key");
}
