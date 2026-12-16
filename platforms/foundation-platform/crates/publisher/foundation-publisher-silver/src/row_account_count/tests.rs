use super::*;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;

/// A table of every column of `contract` as text, holding `rows`: (key value, pnu, version).
fn table(
    connection: &Connection,
    contract: &LakehouseTableContract,
    name: &str,
    rows: &[(&str, &str, &str)],
) {
    let latest = contract.current_row_latest().expect("a versioned table");
    let columns: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
    connection
        .execute_batch(&format!(
            "CREATE TABLE {name} ({})",
            columns
                .iter()
                .map(|column| format!("{column} VARCHAR"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
        .unwrap();
    for (key, pnu, version) in rows {
        let values: Vec<String> = columns
            .iter()
            .map(|column| {
                if latest.key.contains(column) {
                    format!("'{key}'")
                } else if *column == "pnu" {
                    format!("'{pnu}'")
                } else if latest.newest_first.contains(column) {
                    format!("'{version}'")
                } else {
                    "NULL".to_owned()
                }
            })
            .collect();
        connection
            .execute_batch(&format!(
                "INSERT INTO {name} VALUES ({})",
                values.join(", ")
            ))
            .unwrap();
    }
}

#[test]
fn a_release_s_account_reads_its_rows_drops_the_ones_another_row_of_the_key_beat_and_replaces_what_it_covers(
) {
    let contract =
        industrial_complex_lakehouse_contract_by_table_name("silver.land_use_plan").unwrap();
    let connection = Connection::open_in_memory().unwrap();
    // PNUs of the repository's reserved 99999 range: one group, 99.
    let pnu = |n: u32| format!("99999{n:014}");
    let (a, b, c) = (pnu(1), pnu(2), pnu(3));
    table(
        &connection,
        contract,
        "release_rows",
        &[
            ("k1", &a, "2"),
            ("k1", &a, "1"),
            ("k2", &b, "2"),
            ("k3", &c, "2"),
        ],
    );
    table(
        &connection,
        contract,
        "main_rows",
        &[("k1", &a, "0"), ("k3", &c, "0"), ("k9", &c, "0")],
    );

    let whole = release_account(&connection, contract, "release_rows", Replaces::All).unwrap();
    assert_eq!(
        whole.to_json(),
        serde_json::json!({"unit": "rows", "property": "pnu", "whole": true, "from_empty": false, "groups": {
            "99": {"read": 4, "dropped": {"duplicate_key": 1}, "replaced": 0}}})
    );

    let latest = contract.current_row_latest().unwrap();
    let covered = format!(
        "{} IN (SELECT {} FROM release_rows)",
        latest.key[0], latest.key[0]
    );
    let part = release_account(
        &connection,
        contract,
        "release_rows",
        Replaces::CurrentOf {
            table: "main_rows",
            covered: &covered,
        },
    )
    .unwrap();
    assert_eq!(
        part.to_json()["groups"],
        serde_json::json!({"99": {"read": 4, "dropped": {"duplicate_key": 1}, "replaced": 2}})
    );
    assert_eq!(
        rows_by_group(&connection, "main_rows", &part).unwrap(),
        BTreeMap::from([("99".to_owned(), 3)])
    );
}
