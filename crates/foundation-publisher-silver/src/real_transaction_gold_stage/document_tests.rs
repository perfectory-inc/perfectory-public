//! The document's rules and the exact text it is, on synthetic codes and PNUs (prefix 99999) only.

use std::collections::BTreeMap;

use duckdb::Connection;
use serde_json::{json, Value};

use super::{gold_rows, row_digest_sql, CONTENT_COLUMNS, JSON_DOUBLE};
use crate::real_transaction_placement_stage::place;
use crate::real_transaction_placement_stage::tests::{
    inference, inputs, pnu, Deal, INDUSTRIAL, OTHER, OTHER_NAME,
};

/// `pnu → (document, transaction_total, place_id, row_digest)`.
type Documents = BTreeMap<String, (Value, i64, Option<String>, String)>;
/// One `gold_rows` row as read back.
type GoldRow = (String, String, i64, Option<String>, String);

/// Places the deals and builds the Gold rows; the place of a parcel is `P-<pnu>`.
fn documents(connection: &Connection, scored: bool) -> anyhow::Result<Documents> {
    place(connection, &inference(scored))?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE factory_lots AS \
         SELECT DISTINCT lot AS place_id FROM land WHERE land_category = '공장용지'",
    )?;
    gold_rows(connection)?;
    let rows: Vec<GoldRow> = connection
        .prepare(
            "SELECT pnu, real_transaction_json, transaction_total, place_id, row_digest FROM gold_rows",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    rows.into_iter()
        .map(|(p, text, total, id, digest)| {
            Ok((p, (serde_json::from_str(&text)?, total, id, digest)))
        })
        .collect()
}

fn rows(deals: &[Deal]) -> Vec<String> {
    deals.iter().map(Deal::row).collect()
}

#[test]
fn a_document_is_its_parcels_own_deals_and_nothing_of_its_dong() -> anyhow::Result<()> {
    let (factory, empty, house, bare) = (
        pnu(OTHER, 5, 0),
        pnu(OTHER, 6, 0),
        pnu(OTHER, 7, 0),
        pnu(OTHER, 8, 0),
    );
    let mut home = Deal::new("h-1", OTHER_NAME, "7", "2098-03-01");
    home.dataset = "real_transaction_detached_house_trade".to_owned();
    let deals = rows(&[
        Deal::new("m-1", OTHER_NAME, "3**", "2098-04-02"),
        Deal::new("o-1", OTHER_NAME, "5", "2098-02-01").land(800.0),
        home,
    ]);
    let land = [
        (factory.clone(), "공장용지", 800.0),
        (empty.clone(), "공장용지", 700.0),
        (house.clone(), "대", 300.0),
        (bare.clone(), "대", 300.0),
    ];
    let parcels = [factory.clone(), empty.clone(), house.clone(), bare];
    let docs = documents(&inputs(&deals, &[], &parcels, &land, &[])?, false)?;
    // The masked deal is on no parcel's document. A factory lot without a deal says so, and any
    // other parcel without one has no document.
    assert_eq!(
        docs.iter()
            .map(|(pnu, (_, total, ..))| (pnu.clone(), *total))
            .collect::<Vec<_>>(),
        [(factory.clone(), 1), (empty.clone(), 0), (house, 1)]
    );
    assert_eq!(
        docs[&empty].0,
        json!({"transactions": [], "transactions_omitted": 0})
    );
    assert_eq!(docs[&factory].0["transactions"][0]["jibun_raw"], json!("5"));
    Ok(())
}

#[test]
fn a_scored_deal_shows_on_its_parcel_with_its_tier_and_accuracy() -> anyhow::Result<()> {
    // The deal is linked to 300 alone; 300-1, of the same 본번, shows nothing of it.
    let (pick, neighbour, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 300, 1), pnu(OTHER, 301, 0));
    let deals = rows(&[Deal::new("m-1", OTHER_NAME, "3**", "2098-04-02").land(800.0)]);
    let land = [
        (pick.clone(), "공장용지", 800.0),
        (neighbour.clone(), "공장용지", 500.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [(pick.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(
        &deals,
        &[],
        &[pick.clone(), neighbour.clone(), other],
        &land,
        &ownership,
    )?;
    let docs = documents(&connection, true)?;
    let (document, total, id, _) = &docs[&pick];
    let deals = document["transactions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(*total, 1);
    assert_eq!(
        (
            deals[0]["place_identity_grade"].clone(),
            deals[0]["place_tier"].clone(),
            deals[0]["place_accuracy"].clone(),
            deals[0]["place_accuracy_state"].clone(),
            deals[0]["place_lots"].clone(),
        ),
        (
            json!("inferred_score"),
            json!("linked"),
            json!(0.995),
            json!("measured"),
            Value::Null
        )
    );
    assert!(document.get("main_lot_group_pnus").is_none());
    assert_eq!(id.as_deref(), Some(format!("P-{pick}").as_str()));
    let (neighbour_doc, neighbour_total, ..) = &docs[&neighbour];
    assert_eq!(
        (neighbour_doc["transactions"].clone(), *neighbour_total),
        (json!([]), 0)
    );
    Ok(())
}

#[test]
fn a_deal_of_parcels_sold_together_names_each_by_its_number() -> anyhow::Result<()> {
    let (first, second) = (pnu(OTHER, 300, 0), pnu(OTHER, 300, 1));
    let deals = rows(&[Deal::new("m-1", OTHER_NAME, "3**", "2098-04-02").land(800.0)]);
    let land = [
        (first.clone(), "공장용지", 500.0),
        (second.clone(), "공장용지", 300.0),
    ];
    let ownership = [
        (first.clone(), "2098-05-01", "소유권이전"),
        (second.clone(), "2098-05-01", "소유권이전"),
    ];
    let parcels = [first.clone(), second.clone()];
    let docs = documents(&inputs(&deals, &[], &parcels, &land, &ownership)?, true)?;
    let lots = json!([first, second]);
    for parcel in &parcels {
        assert_eq!(
            docs[parcel].0["transactions"][0]["place_lots"], lots,
            "{parcel}"
        );
    }
    Ok(())
}

#[test]
fn the_document_is_its_fields_in_order() -> anyhow::Result<()> {
    let factory = pnu(OTHER, 5, 0);
    let mut big = Deal::new("o-1", OTHER_NAME, "5", "2098-02-01").land(1000.0);
    // A double past 10⁷ is `DuckDB`'s plain text, not Java's exponent.
    big.building = Some(12_345_678.5);
    let deals = rows(&[big]);
    let land = [(factory.clone(), "공장용지", 1000.0)];
    let connection = inputs(&deals, &[], std::slice::from_ref(&factory), &land, &[])?;
    documents(&connection, false)?;
    let (text, grade): (String, String) = connection.query_row(
        "SELECT g.real_transaction_json, p.place_identity_grade FROM gold_rows g JOIN placed p USING (place_id)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let expected = format!(
        "{{\"transactions\":[{{\"row_key\":\"o-1\",\"dataset_slug\":\"{INDUSTRIAL}\",\
         \"deal_date\":\"2098-02-01\",\"deal_amount_10k_krw\":50000,\"deposit_10k_krw\":null,\
         \"monthly_rent_10k_krw\":null,\"rent_kind\":null,\"building_type\":\"일반\",\"building_use\":\"공장\",\
         \"building_name\":null,\"building_area_m2\":12345678.5,\"building_area_kind\":\"total_floor\",\
         \"land_area_m2\":1000.0,\"land_area_kind\":\"plottage\",\"floor\":null,\"build_year\":2001,\
         \"land_use\":\"계획관리\",\"jimok\":null,\"jibun_raw\":\"5\",\"share_dealing_type\":null,\
         \"dealing_gbn\":\"중개거래\",\"cancelled\":false,\"cancel_date\":null,\
         \"place_identity_grade\":\"{grade}\",\"place_tier\":null,\
         \"place_accuracy\":null,\"place_accuracy_state\":null,\"place_lots\":null,\"place_area_as_of\":null,\"place_zone_as_of\":null,\"place_candidate_count\":null,\"place_probability\":null,\
         \"sold\":\"whole\",\"price_10k_krw_per_m2\":50.0,\"price_basis\":\"land\"}}],\
         \"transactions_omitted\":0}}"
    );
    assert_eq!(text, expected);
    Ok(())
}

/// The digest is of every content column: changing any one of them changes it.
#[test]
fn every_content_column_moves_the_row_digest() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let digest = |values: &[String]| -> anyhow::Result<String> {
        let select = CONTENT_COLUMNS
            .iter()
            .zip(values)
            .map(|(column, value)| format!("{value} AS {column}"))
            .collect::<Vec<_>>()
            .join(", ");
        Ok(connection.query_row(
            &format!("SELECT {} FROM (SELECT {select})", row_digest_sql()),
            [],
            |row| row.get(0),
        )?)
    };
    let number = |value: i64| format!("CAST({value} AS BIGINT)");
    let base: Vec<String> = CONTENT_COLUMNS
        .iter()
        .map(|column| match *column {
            "transaction_total" => number(1),
            other => format!("'{other}'"),
        })
        .collect();
    let first = digest(&base)?;
    assert_eq!(first.len(), 64);
    for (index, column) in CONTENT_COLUMNS.iter().enumerate() {
        let other = if *column == "transaction_total" {
            number(2)
        } else {
            "'other'".to_owned()
        };
        for changed in ["NULL".to_owned(), other] {
            let mut values = base.clone();
            values[index].clone_from(&changed);
            assert_ne!(digest(&values)?, first, "{column} = {changed}");
        }
    }
    Ok(())
}

#[test]
fn past_the_document_bound_the_oldest_deals_are_left_out() -> anyhow::Result<()> {
    let factory = pnu(OTHER, 5, 0);
    // ~600 characters a deal: 600 deals are past 255 KiB.
    let deals: Vec<Deal> = (0..600)
        .map(|n| {
            let mut deal = Deal::new(
                &format!("k-{n:04}"),
                OTHER_NAME,
                "5",
                &format!("2097-{:02}-{:02}", n % 12 + 1, n % 28 + 1),
            );
            deal.dataset = "real_transaction_detached_house_trade".to_owned();
            deal
        })
        .collect();
    let land = [(factory.clone(), "대", 1000.0)];
    let connection = inputs(
        &rows(&deals),
        &[],
        std::slice::from_ref(&factory),
        &land,
        &[],
    )?;
    let docs = documents(&connection, false)?;
    let (document, total, ..) = &docs[&factory];
    let kept = document["transactions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let omitted = document["transactions_omitted"]
        .as_i64()
        .unwrap_or_default();
    assert_eq!(*total, 600);
    assert!(omitted > 0, "{omitted}");
    assert_eq!(i64::try_from(kept.len())? + omitted, 600);
    // Newest first, and the kept ones are the newest.
    let days: Vec<String> = kept
        .iter()
        .map(|d| d["deal_date"].as_str().unwrap_or_default().to_owned())
        .collect();
    let mut sorted = days.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(days, sorted);
    let text: String =
        connection.query_row("SELECT real_transaction_json FROM gold_rows", [], |row| {
            row.get(0)
        })?;
    assert!(
        text.chars().count() <= 256 * 1024,
        "{}",
        text.chars().count()
    );
    Ok(())
}

#[test]
fn a_double_is_duckdbs_own_text_and_json() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(JSON_DOUBLE)?;
    for (value, text) in [
        (0.0, "0.0"),
        (12.5, "12.5"),
        (9_999_999.9, "9999999.9"),
        (10_000_000.0, "10000000.0"),
        (12_345_678.9, "12345678.9"),
        (120_000_000.0, "120000000.0"),
        (f64::NAN, "\"NaN\""),
        (f64::INFINITY, "\"Infinity\""),
    ] {
        let found: String =
            connection.query_row("SELECT json_double(CAST(? AS DOUBLE))", [value], |row| {
                row.get(0)
            })?;
        assert_eq!(found, text, "{value}");
    }
    Ok(())
}
