//! Synthetic codes only (시도 98 and 99, which no real parcel has).

use std::collections::BTreeMap;

use anyhow::Context;
use duckdb::Connection;

use super::{
    ensure_no_pnu_column, link_counts, load_inputs, panel, parse_place_methods, place,
    place_methods, rules_version, scopes, PlaceMethod, CODE_PAIR_METHOD, SOURCE, SOURCE_PNU_METHOD,
    STEP_THREE_RELATIONS,
};
use crate::parcel_nearby_stage::Source;
use crate::place_id_release_stage::PAIR_SOURCE;

/// A title: (key, hub key, extraction instant).
type Title = (&'static str, &'static str, &'static str);

/// A bridge row: (id, code, `valid_from`, `valid_to`).
type Period = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const TITLES: &[Title] = &[
    // Placed by the period its date falls in: before and after the id changed on 2099-09-01.
    ("t-before", "9999910200000080000", "2099-07-14 20:00:00+00"),
    ("t-after", "9999910200000080000", "2099-10-01 00:00:00+00"),
    // 2099-08-31 16:00 UTC is 2099-09-01 01:00 in Seoul: the later period's.
    (
        "t-seoul-day",
        "9999910200000080000",
        "2099-08-31 16:00:00+00",
    ),
    // A code the bridge holds no period of but a code pair carries.
    ("t-pair", "9999810200000070000", "2099-10-01 00:00:00+00"),
    // The id its period gives was redirected.
    (
        "t-redirected",
        "9999910500000010000",
        "2099-10-01 00:00:00+00",
    ),
    // A code with two ids and no period covering the date.
    (
        "t-ambiguous",
        "9999910300000050000",
        "2099-01-01 00:00:00+00",
    ),
    // A code whose only period does not cover the date: its one id.
    ("t-one-id", "9999910600000020000", "2099-01-01 00:00:00+00"),
    // Step 1's reasons.
    ("t-block", "9999910200200010000", "2099-10-01 00:00:00+00"),
    (
        "t-no-sigungu",
        "9900010200000010000",
        "2099-10-01 00:00:00+00",
    ),
    ("t-no-dong", "9999900000000010000", "2099-10-01 00:00:00+00"),
    ("t-no-lot", "9999910200000000000", "2099-10-01 00:00:00+00"),
    ("t-unparsed", "99999102000000800", "2099-10-01 00:00:00+00"),
    // Step 2's reasons: a 법정동 the bridge has no code of, a 본번 it has but not the lot, neither.
    ("t-pending", "9999970000000010000", "2099-10-01 00:00:00+00"),
    (
        "t-lot-absent",
        "9999910200000080001",
        "2099-10-01 00:00:00+00",
    ),
    ("t-retired", "9999910200000990000", "2099-10-01 00:00:00+00"),
    // Another 시도.
    (
        "t-other-sido",
        "9811110100000010000",
        "2099-10-01 00:00:00+00",
    ),
];

const PERIODS: &[Period] = &[
    ("b", "9999910200100080000", "2099-06-01", Some("2099-09-01")),
    ("c", "9999910200100080000", "2099-09-01", None),
    ("a", "9999810200100070000", PAIR_SOURCE, Some(PAIR_SOURCE)),
    ("e", "9999910500100010000", "2099-06-01", None),
    ("g", "9999910300100050000", "2099-06-01", Some("2099-07-01")),
    ("h", "9999910300100050000", "2099-07-01", None),
    ("i", "9999910600100020000", "2099-06-01", None),
    ("j", "9811110100100010000", "2099-06-01", None),
];

/// (id, redirected to): e → f → k.
const REDIRECTS: &[(&str, &str)] = &[("e", "f"), ("f", "k")];

fn connection() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE silver_building_register_title (mgm_bldrgst_pk VARCHAR, \
           register_parcel_key VARCHAR, ingested_at_utc TIMESTAMPTZ, valid_from_utc TIMESTAMPTZ, \
           row_state VARCHAR, dong_name_raw VARCHAR, main_or_annex_kind VARCHAR, \
           purpose_name_raw VARCHAR, building_area_m2 DOUBLE, floor_area_m2 DOUBLE, \
           ground_floor_count INTEGER, basement_floor_count INTEGER, approval_date_raw VARCHAR, \
           register_kind_name_raw VARCHAR); \
         CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, version_seq BIGINT, row_state VARCHAR); \
         CREATE TABLE gold_place_id_registry (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           status VARCHAR, redirect_to VARCHAR, version_seq BIGINT, row_state VARCHAR);",
    )?;
    for (key, hub, at) in TITLES {
        connection.execute(
            "INSERT INTO silver_building_register_title VALUES (?, ?, CAST(? AS TIMESTAMPTZ), \
             CAST(? AS TIMESTAMPTZ), NULL, '가동', '0', '공장', 10.5, 21.0, 2, 0, '20990101', '일반')",
            duckdb::params![key, hub, at, at],
        )?;
    }
    for (id, code, from, to) in PERIODS {
        connection.execute(
            "INSERT INTO gold_place_id_bridge VALUES ('parcel', substr(?, 1, 2), ?, ?, ?, ?, 1, NULL)",
            duckdb::params![code, id, code, from, to],
        )?;
    }
    for (id, to) in REDIRECTS {
        connection.execute(
            "INSERT INTO gold_place_id_registry VALUES ('parcel', '99', ?, 'redirected', ?, 1, NULL)",
            duckdb::params![id, to],
        )?;
    }
    connection.execute(
        "INSERT INTO gold_place_id_registry VALUES ('parcel', '99', 'k', 'current', NULL, 1, NULL)",
        [],
    )?;
    Ok(connection)
}

fn methods() -> Vec<PlaceMethod> {
    [SOURCE_PNU_METHOD, CODE_PAIR_METHOD]
        .map(|name| PlaceMethod {
            name: name.to_owned(),
            kind: "official".to_owned(),
            version: 1,
        })
        .to_vec()
}

/// Each title's (place id, method, reason).
type Placed = BTreeMap<String, (Option<String>, Option<String>, Option<String>)>;

fn placed(sido: Option<&str>) -> anyhow::Result<(Connection, Placed)> {
    let connection = connection()?;
    load_inputs(&connection, &Source::Local, sido)?;
    place(&connection, &methods())?;
    let mut statement =
        connection.prepare("SELECT row_key, place_id, method, unresolved_reason FROM link_rows")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?)))
        })?
        .collect::<Result<Placed, _>>()?;
    drop(statement);
    Ok((connection, rows))
}

fn found(id: &str, method: &str) -> (Option<String>, Option<String>, Option<String>) {
    (Some(id.to_owned()), Some(method.to_owned()), None)
}

fn unresolved(reason: &str) -> (Option<String>, Option<String>, Option<String>) {
    (None, None, Some(reason.to_owned()))
}

#[test]
fn a_title_takes_the_id_of_its_own_code_on_its_own_day() -> anyhow::Result<()> {
    let (_, rows) = placed(None)?;
    assert_eq!(rows["t-before"], found("b", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-after"], found("c", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-seoul-day"], found("c", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-one-id"], found("i", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-other-sido"], found("j", SOURCE_PNU_METHOD));
    Ok(())
}

#[test]
fn a_code_only_a_pair_carries_is_placed_by_the_code_change_and_a_redirect_is_followed(
) -> anyhow::Result<()> {
    let (_, rows) = placed(None)?;
    assert_eq!(rows["t-pair"], found("a", CODE_PAIR_METHOD));
    assert_eq!(rows["t-redirected"], found("k", SOURCE_PNU_METHOD));
    Ok(())
}

#[test]
fn a_row_no_method_places_says_why() -> anyhow::Result<()> {
    let (_, rows) = placed(None)?;
    for (key, reason) in [
        ("t-ambiguous", "vintage_ambiguous"),
        ("t-block", "block_lot"),
        ("t-no-sigungu", "no_source_code"),
        ("t-no-dong", "no_legal_dong"),
        ("t-no-lot", "no_lot"),
        ("t-unparsed", "unparsed"),
        ("t-pending", "registry_pending"),
        ("t-lot-absent", "lot_absent"),
        ("t-retired", "retired_without_history"),
    ] {
        assert_eq!(rows[key], unresolved(reason), "{key}");
    }
    assert_eq!(rows.len(), TITLES.len());
    Ok(())
}

#[test]
fn a_link_line_names_the_source_its_own_code_its_date_and_the_rules() -> anyhow::Result<()> {
    let (connection, _) = placed(None)?;
    let (source, pnu, date, kind, version, rules): (String, String, String, String, i64, String) =
        connection.query_row(
            "SELECT source, source_pnu, CAST(vintage_date AS VARCHAR), method_kind, method_version, \
             rules_version FROM link_rows WHERE row_key = 't-seoul-day'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )?;
    assert_eq!(source, SOURCE);
    // The hub's own code, as it is: no crosswalk rewrote it (root ADR-0646 §1.6).
    assert_eq!(pnu, "9999910200100080000");
    assert_eq!(date, "2099-09-01");
    assert_eq!((kind.as_str(), version), ("official", 1));
    assert_eq!(rules, rules_version(&methods()));
    Ok(())
}

#[test]
fn one_sido_reads_only_its_titles_and_codes() -> anyhow::Result<()> {
    let (connection, rows) = placed(Some("98"))?;
    assert_eq!(rows.keys().collect::<Vec<_>>(), ["t-other-sido"]);
    assert_eq!(rows["t-other-sido"], found("j", SOURCE_PNU_METHOD));
    assert_eq!(scopes(&connection)?, ["98"]);
    let connection = self::connection()?;
    assert!(load_inputs(&connection, &Source::Local, Some("9")).is_err());
    Ok(())
}

#[test]
fn the_panel_holds_each_ids_titles_and_reads_no_pnu() -> anyhow::Result<()> {
    let (connection, _) = placed(None)?;
    panel(&connection)?;
    let (count, json): (i64, String) = connection.query_row(
        "SELECT title_count, buildings_json FROM panel_rows WHERE place_id = 'c'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(count, 2);
    let buildings: serde_json::Value = serde_json::from_str(&json)?;
    let keys: Vec<&str> = buildings
        .as_array()
        .context("buildings_json is a list")?
        .iter()
        .filter_map(|building| building["mgm_bldrgst_pk"].as_str())
        .collect();
    assert_eq!(keys, ["t-after", "t-seoul-day"]);
    let unplaced: i64 = connection.query_row(
        "SELECT count(*) FROM panel_rows WHERE place_id IS NULL",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(unplaced, 0);
    // A join on a PNU does not bind: no step-3 relation has one (root ADR-0646 §3.1).
    assert!(connection
        .execute_batch("SELECT * FROM place_links l JOIN title_documents t ON l.source_pnu = t.pnu")
        .is_err());
    ensure_no_pnu_column(&connection, &STEP_THREE_RELATIONS)?;
    assert!(ensure_no_pnu_column(&connection, &["link_rows"]).is_err());
    connection.execute_batch("CREATE TABLE keyed (pnu VARCHAR)")?;
    assert!(ensure_no_pnu_column(&connection, &["keyed"]).is_err());
    Ok(())
}

#[test]
fn the_counts_name_each_method_and_reason_by_sido() -> anyhow::Result<()> {
    let (connection, _) = placed(None)?;
    let counts = link_counts(&connection)?;
    assert_eq!(counts["99"]["method:source_pnu"], 5);
    assert_eq!(counts["99"]["method:code_change_official"], 1);
    assert_eq!(counts["99"]["reason:vintage_ambiguous"], 1);
    assert_eq!(counts["98"]["method:source_pnu"], 1);
    Ok(())
}

/// The contract names both methods, each official; a list without one, or with the place line
/// declared another stage or inferred, is refused.
#[test]
fn the_methods_are_the_method_lists_place_lines() -> anyhow::Result<()> {
    assert_eq!(place_methods()?, methods());
    for refused in [
        serde_json::json!({"link_methods": [
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"}]}),
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "official", "version": 1, "stage": "link"},
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"}]}),
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "inferred", "version": 1, "stage": "place"},
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"}]}),
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "official", "version": 0, "stage": "place"},
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"}]}),
    ] {
        assert!(parse_place_methods(&refused).is_err(), "{refused}");
    }
    Ok(())
}
