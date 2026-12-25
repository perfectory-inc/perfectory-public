use super::*;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;

/// A table of every column of `contract` as text, holding `rows`: (key value, pnu, version).
fn table(
    connection: &Connection,
    contract: &LakehouseTableContract,
    name: &str,
    rows: &[(&str, &str, &str)],
) -> anyhow::Result<()> {
    let latest = contract.current_row_latest().context("a versioned table")?;
    let columns: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
    connection.execute_batch(&format!(
        "CREATE TABLE {name} ({})",
        columns
            .iter()
            .map(|column| format!("{column} VARCHAR"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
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
        connection.execute_batch(&format!(
            "INSERT INTO {name} VALUES ({})",
            values.join(", ")
        ))?;
    }
    Ok(())
}

#[test]
fn a_release_s_account_reads_its_rows_drops_the_ones_another_row_of_the_key_beat_and_replaces_what_it_covers(
) -> anyhow::Result<()> {
    let contract = industrial_complex_lakehouse_contract_by_table_name("silver.land_use_plan")
        .context("the land use plan contract")?;
    let connection = Connection::open_in_memory()?;
    // PNUs of the repository's reserved 99999 range: one group, 99. The table's key is its PNU.
    let pnu = |n: u32| format!("99999{n:014}");
    let (a, b, c, d) = (pnu(1), pnu(2), pnu(3), pnu(9));
    table(
        &connection,
        contract,
        "release_rows",
        &[(&a, &a, "2"), (&a, &a, "1"), (&b, &b, "2"), (&c, &c, "2")],
    )?;
    table(
        &connection,
        contract,
        "main_rows",
        &[(&a, &a, "0"), (&c, &c, "0"), (&d, &d, "0")],
    )?;

    let whole = release_account(&connection, contract, "release_rows", Replaces::All)?;
    assert_eq!(
        whole.to_json(),
        serde_json::json!({"unit": "rows", "property": "pnu", "whole": true, "from_empty": false, "from_snapshots": null, "groups": {
            "99": {"read": 4, "dropped": {"duplicate_key": 1}, "replaced": 0}}})
    );

    let latest = contract.current_row_latest().context("a versioned table")?;
    let key = latest.key.join(", ");
    let covered = format!("({key}) IN (SELECT ({key}) FROM release_rows)");
    let part = release_account(
        &connection,
        contract,
        "release_rows",
        Replaces::CurrentOf {
            table: "main_rows",
            covered: &covered,
        },
    )?;
    assert_eq!(
        part.to_json()["groups"],
        serde_json::json!({"99": {"read": 4, "dropped": {"duplicate_key": 1}, "replaced": 2}})
    );
    assert_eq!(
        rows_by_group(&connection, "main_rows", &part)?,
        BTreeMap::from([("99".to_owned(), 3)])
    );
    Ok(())
}
