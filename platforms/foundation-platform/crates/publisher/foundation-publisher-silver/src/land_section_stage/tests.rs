//! Each land section's own kind build on the parcel profile's synthetic inputs (PNUs under
//! `99999`, `parcel_panel_stage::tests::load`): a row exactly where the profile's section is present,
//! holding the profile's document (one copy of each section's rules), the kind line's columns, and the
//! section's refusals.

use std::collections::BTreeMap;

use anyhow::Context;
use duckdb::Connection;
use serde_json::{Map, Value};

use super::*;
use crate::kind_versions_stage::{ensure_no_commit_tables, read_for_test, KindVersionsStage};
use crate::parcel_panel_stage::tests::{build_all, built, load, EDITION, P1};

/// Each section's kind line (`config/r2-connections.contract.json` `by_pnu_lanes`).
const LANES: [(&str, &LandSection); 6] = [
    ("parcel-zoning", &LAND_ZONING),
    ("parcel-price", &LAND_PRICE),
    ("parcel-characteristics", &LAND_CHARACTERISTICS),
    ("parcel-forest-ledger", &LAND_FOREST_LEDGER),
    ("parcel-transfer-history", &LAND_TRANSFER_HISTORY),
    ("parcel-land-rights", &LAND_RIGHTS),
];

fn build_kind(
    section: &LandSection,
    connection: &Connection,
) -> anyhow::Result<BTreeMap<String, Value>> {
    read_for_test(section, connection, EDITION, "")?;
    section.build(
        connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    ensure_no_commit_tables(connection)?;
    built(connection)
}

/// A row's `columns`, as one object.
fn project(row: &Value, columns: &[&str]) -> Value {
    Value::Object(
        columns
            .iter()
            .map(|column| ((*column).to_owned(), row[*column].clone()))
            .collect::<Map<_, _>>(),
    )
}

/// Whether a section is present, as the Spark kind build judged it: not null and not `[]`.
fn present(section: &Value) -> bool {
    !section.is_null() && section.as_array().is_none_or(|list| !list.is_empty())
}

#[test]
fn each_kind_holds_its_profile_section_where_present() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, "")?;
    let profile = build_all(&connection)?;
    for section in LAND_SECTIONS {
        let connection = Connection::open_in_memory()?;
        load(&connection, "")?;
        let rows = build_kind(section, &connection)?;
        let expected: BTreeMap<String, Value> = profile
            .iter()
            .filter(|(_, row)| present(&row[section.columns[0]]))
            .map(|(pnu, row)| (pnu.clone(), project(row, section.columns)))
            .collect();
        assert!(
            !expected.is_empty(),
            "{}: the fixture holds none",
            section.row_set
        );
        for (pnu, row) in &rows {
            assert_eq!(row["attached_via"], Value::Null, "{pnu}");
            assert!(row["row_digest"].is_string(), "{pnu}");
        }
        let got: BTreeMap<String, Value> = rows
            .iter()
            .map(|(pnu, row)| (pnu.clone(), project(row, section.columns)))
            .collect();
        assert_eq!(got, expected, "{}", section.row_set);
    }
    Ok(())
}

#[test]
fn a_kind_refuses_what_its_section_refuses() -> anyhow::Result<()> {
    for (section, extra, refusal) in [
        (
            &LAND_CHARACTERISTICS,
            format!(
                "INSERT INTO silver_land_characteristic VALUES ('{P1}', '대', 3.0, NULL, NULL, NULL, \
                 NULL, 's1', TIMESTAMP '2099-01-01', NULL);"
            ),
            "duplicate PNU rows",
        ),
        (
            &LAND_TRANSFER_HISTORY,
            format!(
                "INSERT INTO silver_land_transfer_history VALUES ('{P1}', 9, ' ', '1', 'x', NULL, NULL, \
                 '대', 1.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL);"
            ),
            "without parcel_history_seq",
        ),
    ] {
        let connection = Connection::open_in_memory()?;
        load(&connection, &extra)?;
        let Err(refused) = build_kind(section, &connection) else {
            anyhow::bail!("{refusal}: taken");
        };
        assert!(format!("{refused:#}").contains(refusal), "{refused:#}");
    }
    Ok(())
}

#[test]
fn each_section_carries_its_kind_lines_columns_and_reads_its_row_set() -> anyhow::Result<()> {
    let names: Vec<&str> = LANES.iter().map(|(_, section)| section.row_set).collect();
    assert_eq!(
        names,
        LAND_SECTIONS
            .iter()
            .map(|section| section.row_set)
            .collect::<Vec<_>>()
    );
    for (lane, section) in LANES {
        let table = format!("gold.{}", lane.replace('-', "_"));
        let contract = lakehouse_domain::by_pnu_kind_tables()
            .iter()
            .find(|contract| contract.table_name == table)
            .with_context(|| format!("no kind table {table}"))?;
        let content: Vec<&str> = contract
            .columns
            .iter()
            .map(|column| column.name)
            .filter(|name| {
                ![
                    "pnu",
                    "attached_via",
                    "place_id",
                    "place_unit",
                    "place_code_until",
                    "row_digest",
                    "source_snapshot_id",
                    "published_at_utc",
                ]
                .contains(name)
            })
            .collect();
        assert_eq!(content, section.columns, "{lane}");
        // The kind line's place identity gave the table its place id; the section carries it.
        assert!(
            contract
                .columns
                .iter()
                .any(|column| column.name == "place_id")
                && section.carries_place_id(),
            "{lane}"
        );
        assert_eq!(section.row_sets().len(), 1, "{lane}");
        assert!(
            section.inputs().contains(&section.row_sets()[0].source),
            "{lane}"
        );
    }
    Ok(())
}

#[test]
fn a_zone_code_walks_up_to_its_anchor_or_dies() {
    let parents: BTreeMap<String, Option<String>> = [
        ("UQA110", Some("UQA100")),
        ("UQA100", None),
        ("UQX1", Some("UQX2")),
        ("UQX2", None),
        ("LOOP1", Some("LOOP2")),
        ("LOOP2", Some("LOOP1")),
    ]
    .into_iter()
    .map(|(code, parent)| (code.to_owned(), parent.map(str::to_owned)))
    .collect();
    assert_eq!(anchor_of("UQA110", &parents).as_deref(), Some("UQA100"));
    assert_eq!(anchor_of("UQA001", &parents).as_deref(), Some("UQA001"));
    assert_eq!(anchor_of("UQX1", &parents), None);
    assert_eq!(anchor_of("LOOP1", &parents), None);
    assert_eq!(anchor_of("UNKNOWN", &parents), None);
}
