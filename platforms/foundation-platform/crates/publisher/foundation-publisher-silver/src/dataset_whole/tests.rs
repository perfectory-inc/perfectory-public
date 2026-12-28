//! What a whole table's definition may say, and each folder's rules over its own made-up inputs (codes under `98` and
//! `99`, invented names).

use duckdb::Connection;

use super::WholeDataset;
use crate::{
    dataset_folders::{dataset, Dataset},
    dataset_stage::contract,
    duckdb_parquet_stage::{contract_table, create_contract_table},
    input_source::Source,
    place_door,
    whole_table_stage::WholeTableStage,
};

mod factory_industries;
mod industrial_complexes;
mod search_names;

const STAMP: &str = "2099-01-02T03:04:05Z";

fn folder(path: &str) -> anyhow::Result<&'static WholeDataset> {
    match dataset(path)? {
        Dataset::Whole(stage) => Ok(stage),
        _ => anyhow::bail!("{path} is not built whole"),
    }
}

/// Fills the input `table` with `rows` (a query naming any of its columns).
fn fill(connection: &Connection, table: &str, rows: &str) -> anyhow::Result<()> {
    contract_table(
        connection,
        contract(table)?,
        &Source::Local.of(table)?,
        rows,
    )
}

/// Every input of `stage`, empty.
fn empty_inputs(connection: &Connection, stage: &WholeDataset) -> anyhow::Result<()> {
    for table in stage.inputs() {
        create_contract_table(connection, contract(table)?, &Source::Local.of(table)?)?;
    }
    Ok(())
}

/// The digests of `built`, in the order of `key`.
fn digests(connection: &Connection, key: &str) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!("SELECT row_digest FROM built ORDER BY {key}"))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn a_whole_table_names_its_key_its_reads_and_its_sql() {
    let definition =
        include_str!("../../../../../datasets/national/industrial-complexes/dataset.yaml");
    let files = [("document.sql", "SELECT * FROM complexes")];
    assert!(WholeDataset::of(definition, &files).is_ok());
    for (from, to) in [
        ("split: whole", "split: sido"),
        ("split: whole", "split: whole\nrenumbering_reissues: [name]"),
        ("key: [complex_id]", "key: [name]"),
        (
            "columns: [code, current_code]",
            "columns: [code, no_such_column]",
        ),
        ("    columns: [code, current_code]\n", ""),
        ("  codes:", "  document:"),
        ("  complexes:", "  parcels:"),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(WholeDataset::of(&changed, &files).is_err(), "{to}");
    }
}

/// A number becomes its place by the one rule of every table: as written when a place has held it, else under the codes
/// the registry knows its 동 by, when one place has it there. The registry knows 9999940101 by its former code too, where
/// lot 3 was another place's.
#[test]
fn a_number_a_source_wrote_becomes_its_place_through_the_door() -> anyhow::Result<()> {
    let definition = |columns: &str| {
        format!(
            "table: gold.search_name\nkey: [name_id]\nsplit: whole\nreads:\n  lots:\n    \
             table: silver.registered_factory\n    columns: [{columns}]\n  codes:\n    \
             table: silver.legal_dong_code_current\n    columns: [code]\nsql: document.sql"
        )
    };
    let files = [(
        "document.sql",
        "SELECT company_name AS name_id, 'factory' AS kind, company_name AS name, company_name AS display_name, \
         '[]' AS aliases_json, 'ㄱ' AS chosung, NULL AS sido, NULL AS sigungu, \
         left(d.shown_pnu, 10) AS legal_dong_code, d.place_id, NULL AS complex_id, NULL AS lon, NULL AS lat, \
         d.shown_pnu AS register_json FROM lots LEFT JOIN door d USING (pnu)",
    )];
    let dataset = WholeDataset::of(&definition("company_name, pnu"), &files)?;
    assert_eq!(
        dataset.inputs(),
        [
            "silver.legal_dong_code_current",
            "silver.registered_factory",
            "gold.place_id_registry",
            "gold.place_number"
        ],
        "the door's tables are read once each"
    );
    assert!(
        WholeDataset::of(&definition("company_name"), &files).is_err(),
        "no read has a number to look up"
    );
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(&place_door::test_places(&[
        ("P-STAYS", "99999101", &["9999910101100010000"]),
        (
            "P-MOVED",
            "99999101",
            &["9999920101100020000", "9999910101100020000"],
        ),
        ("P-HELD", "99999301", &["9999930101100030000"]),
        ("P-SITE", "99999401", &["9999940101100030000"]),
        (
            "P-BOTH",
            "99999301",
            &["9999940101100040000", "9999930101100040000"],
        ),
        ("P-NEW", "99999401", &["9999940101100050000"]),
    ]))?;
    // The 동 9999940101 was 9999930101 once, and 9999950101 before that.
    connection.execute_batch(&place_door::test_codes(&[(
        "9999940101",
        &["9999930101", "9999950101"],
    )]))?;
    fill(
        &connection,
        "silver.registered_factory",
        "SELECT *, 's' AS source_snapshot_id, TIMESTAMP '2099-01-01' AS ingested_at_utc \
         FROM (VALUES ('가', '9999910101100010000'), ('나', '9999910101100020000'), \
           ('다', '9999930101100030000'), ('라', '9999950101100030000'), ('마', '9999950101100990000'), \
           ('바', NULL), ('사', '9999910101100010000'), ('아', '9999950101100040000'), \
           ('자', '9999950101100050000'), ('차', '9999930101100050000')) AS t(company_name, pnu)",
    )?;
    assert_eq!(
        dataset.build_from(&connection, &Source::Local, "1/2", STAMP)?,
        10
    );
    let placed = connection
        .prepare("SELECT name, place_id, register_json FROM built ORDER BY name")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<Vec<(String, Option<String>, Option<String>)>, _>>()?;
    let at = |name: &str, place: Option<(&str, &str)>| {
        (
            name.to_owned(),
            place.map(|(id, _)| id.to_owned()),
            place.map(|(_, shown)| shown.to_owned()),
        )
    };
    assert_eq!(
        placed,
        [
            at("가", Some(("P-STAYS", "9999910101100010000"))),
            at("나", Some(("P-MOVED", "9999920101100020000"))),
            at("다", Some(("P-HELD", "9999930101100030000"))),
            at("라", None),
            at("마", None),
            at("바", None),
            at("사", Some(("P-STAYS", "9999910101100010000"))),
            at("아", Some(("P-BOTH", "9999940101100040000"))),
            at("자", Some(("P-NEW", "9999940101100050000"))),
            at("차", Some(("P-NEW", "9999940101100050000"))),
        ]
    );
    Ok(())
}

#[test]
fn a_column_the_table_does_not_take_or_a_required_one_left_empty_is_refused() -> anyhow::Result<()>
{
    let definition =
        "table: gold.search_name\nkey: [name_id]\nsplit: whole\nreads:\n  codes:\n    \
         table: silver.legal_dong_code_current\n    columns: [code]\nsql: document.sql";
    let names = |sql: &'static str| WholeDataset::of(definition, &[("document.sql", sql)]);
    let connection = Connection::open_in_memory()?;
    fill(
        &connection,
        "silver.legal_dong_code_current",
        "SELECT '9999910100' AS code",
    )?;
    let build =
        |sql: &'static str| names(sql)?.build_from(&connection, &Source::Local, "1/2", STAMP);
    let refused = |sql| build(sql).err().map(|error| format!("{error:#}"));
    assert_eq!(
        build(
            "SELECT code AS name_id, 'region' AS kind, code AS name, code AS display_name, '[]' AS aliases_json, \
             'ㄱ' AS chosung, NULL AS sido, NULL AS sigungu, NULL AS legal_dong_code, NULL AS place_id, \
             NULL AS complex_id, NULL AS lon, NULL AS lat, NULL AS register_json FROM codes"
        )?,
        1
    );
    assert_eq!(
        refused(
            "SELECT code AS name_id, 'region' AS kind, NULL AS name, code AS display_name, NULL AS aliases_json, \
             'ㄱ' AS chosung, NULL AS sido, NULL AS sigungu, NULL AS legal_dong_code, NULL AS place_id, \
             NULL AS complex_id, NULL AS lon, NULL AS lat, NULL AS register_json FROM codes"
        )
        .as_deref(),
        Some("gold.search_name: rows hold nothing in the required name, aliases_json")
    );
    assert!(
        refused("SELECT code AS name_id, 1 AS row_digest FROM codes")
            .is_some_and(|why| why.contains("returns row_digest"))
    );
    assert!(refused("SELECT code AS name_id FROM codes")
        .is_some_and(|why| why.contains("the columns of gold.search_name")));
    Ok(())
}
