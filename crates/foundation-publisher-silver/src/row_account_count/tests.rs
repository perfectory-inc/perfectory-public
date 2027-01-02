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
            "99": {"read": 4, "dropped": {"duplicate_key": 1}, "replaced": 0}}, "unread_values": {}, "as_of": {}})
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

#[test]
fn the_rows_a_load_read_say_their_newest_day_and_the_cells_that_gave_no_value() -> anyhow::Result<()>
{
    let held = |table: &str, rows: &str| -> anyhow::Result<serde_json::Value> {
        let contract = industrial_complex_lakehouse_contract_by_table_name(table)
            .with_context(|| format!("no contract for {table}"))?;
        let connection = Connection::open_in_memory()?;
        let mut account = RowAccount::changing_of(Unit::Rows, contract);
        add_held(&connection, contract, rows, &mut account)?;
        Ok(account.to_json())
    };
    // The month the owner's share is of, before the day the file is of; a year mistyped to come is no day.
    let owners = held(
        "silver.land_ownership",
        "(SELECT * FROM (VALUES ('99999', '2019-11', '2020-01-03'), ('99998', '2019-12', '2020-01-03'), \
           ('98999', '2919-12', NULL), ('98999', NULL, '2020-01-03')) AS t(pnu, base_year_month, data_reference_date))",
    )?;
    assert_eq!(owners["as_of"], serde_json::json!({"99": "2019-12"}));
    assert_eq!(owners["unread_values"], serde_json::json!({}));
    let prices = held(
        "silver.land_individual_price",
        "(SELECT * FROM (VALUES ('99999', '2019', '1', '2020-01-03')) \
           AS t(pnu, base_year, base_month, data_reference_date))",
    )?;
    assert_eq!(prices["as_of"], serde_json::json!({"99": "2019-01"}));
    // A release that says its day only in its name.
    let addresses = held(
        "silver.juso_road_address",
        "(SELECT * FROM (VALUES ('99999', 'synthetic-full:20191201')) AS t(pnu, source_snapshot_id))",
    )?;
    assert_eq!(addresses["as_of"], serde_json::json!({"99": "2019-12-01"}));
    // A table that has no code to read a 시도 from.
    let zones = held(
        "silver.land_use_zone_code",
        "(SELECT 'synthetic-full:20191201' AS source_snapshot_id)",
    )?;
    assert_eq!(zones["as_of"], serde_json::json!({"all": "2019-12-01"}));
    // An area of 0 and a floor of 0 the rules place nowhere were read; words and an area under 0 were not.
    let floors = held(
        "silver.building_register_floor",
        "(SELECT *, '99999' AS pnu FROM (VALUES (TIMESTAMPTZ '2019-11-01 00:00:00+00', 0.0, '0', NULL, '0'), \
           (NULL, NULL, '-3', 2, '2'), (NULL, NULL, '넓이', NULL, '층'), (NULL, NULL, ' ', NULL, NULL)) \
           AS t(valid_from_utc, area_m2, area_m2_raw, floor_number, floor_number_raw))",
    )?;
    assert_eq!(floors["as_of"], serde_json::json!({"99": "2019-11"}));
    assert_eq!(
        floors["unread_values"],
        serde_json::json!({"area_m2": {"written": 3, "unread": 2}, "floor_number": {"written": 3, "unread": 1}})
    );
    Ok(())
}

#[test]
fn an_export_s_summary_says_the_rows_it_left_and_the_cells_it_read() -> anyhow::Result<()> {
    let said = said_of_summary(&serde_json::json!({
        "rejected_row_reasons": {"pnu_length_17": 2, "blank_pnu": 0}, "rejected_row_count": 2,
        "unread_values": {"area_m2": {"written": 9, "unread": 1}}}))?;
    assert_eq!(said.unkept.len(), 1);
    assert_eq!(
        said.cells["area_m2"],
        Cells {
            written: 9,
            unread: 1
        }
    );
    // An export that reads no number says none, and one that says them otherwise is refused.
    assert!(said_of_summary(&serde_json::json!({}))?.cells.is_empty());
    assert!(said_of_summary(&serde_json::json!({"unread_values": {"area_m2": 1}})).is_err());
    Ok(())
}
