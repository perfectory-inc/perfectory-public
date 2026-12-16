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
        serde_json::json!({"unit": "rows", "property": "pnu", "whole": true, "from_empty": false, "groups": {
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

/// An edition appended again replaces the load before it: the account of a factory file staged
/// once more holds the table at one edition's rows, not two (2026-12-16: `silver.registered_factory`
/// held its one 기준일 of 220,705 rows twice).
#[test]
fn an_edition_staged_again_replaces_the_heads_newest_load() -> anyhow::Result<()> {
    let contract = industrial_complex_lakehouse_contract_by_table_name("silver.registered_factory")
        .context("the factory contract")?;
    let connection = Connection::open_in_memory()?;
    let pnu = |n: u32| format!("99999{n:014}");
    // Every column as text; the PNU, its 법정동 code, the edition and the load set, the rest NULL.
    let rows = |name: &str, loads: &[(&str, &str, &str)]| -> anyhow::Result<()> {
        let columns: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
        let values = loads
            .iter()
            .map(|(parcel, edition, at)| {
                let cells = columns
                    .iter()
                    .map(|column| match *column {
                        "pnu" => format!("'{parcel}'"),
                        "legal_dong_code" => format!("'{}'", &parcel[..10]),
                        "source_snapshot_id" => format!("'{edition}'"),
                        "ingested_at_utc" => format!("'{at}'"),
                        _ => "NULL".to_owned(),
                    })
                    .collect::<Vec<_>>();
                format!("({})", cells.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let typed = columns
            .iter()
            .map(|column| format!("{column} VARCHAR"))
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "CREATE TABLE {name} ({typed}); INSERT INTO {name} VALUES {values};"
        ))?;
        Ok(())
    };
    let (a, b) = (pnu(1), pnu(2));
    // The head: an older edition, then the edition's first load.
    rows(
        "head_rows",
        &[
            (&a, "20991101", "2099-11-02"),
            (&a, "20991201", "2099-12-02"),
            (&b, "20991201", "2099-12-02"),
        ],
    )?;
    // The edition again, every row at the follow's instant.
    rows(
        "staged_rows",
        &[
            (&a, "20991201", "2099-12-09"),
            (&b, "20991201", "2099-12-09"),
        ],
    )?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("staged.parquet");
    connection.execute_batch(&format!(
        "COPY staged_rows TO '{}' (FORMAT parquet)",
        path.to_string_lossy().replace('\\', "/")
    ))?;
    let account = staged_account(
        &connection,
        contract,
        &[StagedFile {
            local_path: path,
            name: "staged".to_owned(),
        }],
        Some("head_rows"),
    )?;
    let groups = account.to_json()["groups"].clone();
    let total = |field: &str| -> u64 {
        groups
            .as_object()
            .map(|groups| {
                groups
                    .values()
                    .filter_map(|group| group[field].as_u64())
                    .sum()
            })
            .unwrap_or_default()
    };
    // Read two, replaced the two of the head's newest load: the table stays at two current rows.
    assert_eq!((total("read"), total("replaced")), (2, 2));
    Ok(())
}
