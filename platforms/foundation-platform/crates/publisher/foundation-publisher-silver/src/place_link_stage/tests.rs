//! Synthetic codes only, in the repository's reserved 99999 range.

use std::collections::BTreeMap;

use anyhow::Context;
use duckdb::Connection;

use super::{
    ensure_no_pnu_column, link_counts, load_shared, load_source, panel, parse_place_methods,
    parse_place_sources, parts, place, place_methods, place_sources, rules_version, scopes, Part,
    PlaceMethod, PlaceSource, CODE_PAIR_METHOD, SOURCE_PNU_METHOD, STEP_THREE_RELATIONS,
    STEWARD_METHOD,
};
use crate::parcel_nearby_stage::Source;

/// A title: (key, hub key, extraction instant).
type Title = (&'static str, &'static str, &'static str);

/// A bridge row: (id, code, `valid_from`, `valid_to`, method).
type Period = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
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
    // A code only a code change's line holds, opened the day the change took effect.
    ("t-pair", "9999910700000070000", "2099-10-01 00:00:00+00"),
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
];

const PERIODS: &[Period] = &[
    (
        "b",
        "9999910200100080000",
        "2099-06-01",
        Some("2099-09-01"),
        None,
    ),
    ("c", "9999910200100080000", "2099-09-01", None, None),
    (
        "a",
        "9999910700100070000",
        "2099-07-01",
        None,
        Some(CODE_PAIR_METHOD),
    ),
    ("e", "9999910500100010000", "2099-06-01", None, None),
    (
        "g",
        "9999910300100050000",
        "2099-06-01",
        Some("2099-07-01"),
        None,
    ),
    ("h", "9999910300100050000", "2099-07-01", None, None),
    ("i", "9999910600100020000", "2099-06-01", None, None),
];

/// (id, redirected to): e → f → k.
const REDIRECTS: &[(&str, &str)] = &[("e", "f"), ("f", "k")];

fn connection() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    // As every engine's connection: the canonical `is_pnu` the recipes ask.
    connection.execute_batch(&crate::duckdb_parquet_stage::session_sql())?;
    connection.execute_batch(
        "CREATE TABLE silver_building_register_title (mgm_bldrgst_pk VARCHAR, \
           register_parcel_key VARCHAR, ingested_at_utc TIMESTAMPTZ, valid_from_utc TIMESTAMPTZ, \
           row_state VARCHAR, dong_name_raw VARCHAR, main_or_annex_kind VARCHAR, \
           purpose_name_raw VARCHAR, building_area_m2 DOUBLE, floor_area_m2 DOUBLE, \
           ground_floor_count INTEGER, basement_floor_count INTEGER, approval_date_raw VARCHAR, \
           register_kind_name_raw VARCHAR); \
         CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, method VARCHAR, version_seq BIGINT, \
           row_state VARCHAR); \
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
    for (id, code, from, to, method) in PERIODS {
        connection.execute(
            "INSERT INTO gold_place_id_bridge VALUES ('parcel', substr(?, 1, 2), ?, ?, ?, ?, ?, 1, NULL)",
            duckdb::params![code, id, code, from, to, method],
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

/// The source's PNU, then the lineage methods a bridge period may name, in the list's order.
fn methods() -> Vec<PlaceMethod> {
    [
        (SOURCE_PNU_METHOD, "official"),
        (CODE_PAIR_METHOD, "official"),
        ("registration_conversion", "official"),
        ("jibun_change", "official"),
        ("parcel_number_change", "official"),
        ("code_change_by_name", "inferred"),
        (STEWARD_METHOD, "inferred"),
    ]
    .map(|(name, kind)| PlaceMethod {
        name: name.to_owned(),
        kind: kind.to_owned(),
        version: 1,
    })
    .to_vec()
}

/// The building register, the method list's first place source.
fn building() -> anyhow::Result<PlaceSource> {
    place_sources()?
        .into_iter()
        .next()
        .context("the method list names no place source")
}

/// Each title's (place id, method, reason).
type Placed = BTreeMap<String, (Option<String>, Option<String>, Option<String>)>;

fn placed_as(source: &PlaceSource, sido: Option<&str>) -> anyhow::Result<(Connection, Placed)> {
    let connection = connection()?;
    load_shared(&connection, &Source::Local, sido)?;
    load_source(
        &connection,
        &Source::Local,
        sido.map_or(Part::Nation, Part::Sido),
        source,
    )?;
    place(&connection, &methods(), source)?;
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

fn placed(sido: Option<&str>) -> anyhow::Result<(Connection, Placed)> {
    placed_as(&building()?, sido)
}

fn found(id: &str, method: &str) -> (Option<String>, Option<String>, Option<String>) {
    (Some(id.to_owned()), Some(method.to_owned()), None)
}

fn unresolved(reason: &str) -> (Option<String>, Option<String>, Option<String>) {
    (None, None, Some(reason.to_owned()))
}

/// A period a lineage link carried names the link's method, and the row it places takes that
/// method and its kind: an inferred link's row is marked inferred (root ADR-0646 §2.4, §4).
#[test]
fn a_row_placed_by_a_carried_period_takes_the_links_method_and_kind() -> anyhow::Result<()> {
    let connection = connection()?;
    connection.execute_batch(
        "UPDATE gold_place_id_bridge SET method = 'code_change_by_name' WHERE place_id = 'c';",
    )?;
    load_shared(&connection, &Source::Local, None)?;
    load_source(&connection, &Source::Local, Part::Nation, &building()?)?;
    place(&connection, &methods(), &building()?)?;
    let (place_id, method, kind): (String, String, String) = connection.query_row(
        "SELECT place_id, method, method_kind FROM link_rows WHERE row_key = 't-after'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        (place_id.as_str(), method.as_str(), kind.as_str()),
        ("c", "code_change_by_name", "inferred")
    );
    Ok(())
}

/// A period a steward's decision carried places its row as inferred; a list without the steward
/// line refuses the run rather than show the row as anything (fail-closed).
#[test]
fn a_steward_period_places_an_inferred_row_and_without_its_line_the_run_is_refused(
) -> anyhow::Result<()> {
    let connection = connection()?;
    connection.execute_batch(&format!(
        "UPDATE gold_place_id_bridge SET method = '{STEWARD_METHOD}' WHERE place_id = 'c';"
    ))?;
    load_shared(&connection, &Source::Local, None)?;
    load_source(&connection, &Source::Local, Part::Nation, &building()?)?;
    let without = methods()
        .into_iter()
        .filter(|method| method.name != STEWARD_METHOD)
        .collect::<Vec<_>>();
    assert!(place(&connection, &without, &building()?).is_err());
    place(&connection, &methods(), &building()?)?;
    let kind: String = connection.query_row(
        "SELECT method_kind FROM link_rows WHERE row_key = 't-after'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(kind, "inferred");
    Ok(())
}

#[test]
fn a_title_takes_the_id_of_its_own_code_on_its_own_day() -> anyhow::Result<()> {
    let (_, rows) = placed(None)?;
    assert_eq!(rows["t-before"], found("b", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-after"], found("c", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-seoul-day"], found("c", SOURCE_PNU_METHOD));
    assert_eq!(rows["t-one-id"], found("i", SOURCE_PNU_METHOD));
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

/// An empty bridge (a table made again, before its first release) places nothing: the run stops
/// rather than writing every row a reason.
#[test]
fn an_empty_bridge_stops_the_run() -> anyhow::Result<()> {
    let connection = connection()?;
    connection.execute_batch("DELETE FROM gold_place_id_bridge;")?;
    let refused = load_shared(&connection, &Source::Local, None)
        .err()
        .context("an empty bridge is refused")?;
    assert!(refused.to_string().contains("holds no parcel line"));
    Ok(())
}

#[test]
fn a_row_no_method_places_says_why() -> anyhow::Result<()> {
    let (_, rows) = placed(None)?;
    for (key, reason) in [
        ("t-ambiguous", "vintage_ambiguous"),
        ("t-block", "block_lot"),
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
    assert_eq!(source, "building_register_title");
    // The hub's own code, as it is: no crosswalk rewrote it (root ADR-0646 §1.6).
    assert_eq!(pnu, "9999910200100080000");
    assert_eq!(date, "2099-09-01");
    assert_eq!((kind.as_str(), version), ("official", 1));
    assert_eq!(rules, rules_version(&methods(), &building()?.recipe));
    assert!(rules.ends_with("+hub_register_key.1"), "{rules}");
    Ok(())
}

#[test]
fn one_sido_reads_only_its_titles_and_codes() -> anyhow::Result<()> {
    let (_, every) = placed(None)?;
    let (connection, sido) = placed(Some("99"))?;
    assert_eq!(sido, every);
    assert_eq!(scopes(&connection)?, ["99"]);
    let (connection, other) = placed(Some("98"))?;
    assert!(other.is_empty());
    let bridge: i64 =
        connection.query_row("SELECT count(*) FROM bridge_rows", [], |row| row.get(0))?;
    assert_eq!(bridge, 0);
    let connection = self::connection()?;
    assert!(load_shared(&connection, &Source::Local, Some("9")).is_err());
    assert!(load_source(&connection, &Source::Local, Part::Sido("9"), &building()?).is_err());
    Ok(())
}

#[test]
fn the_panel_holds_each_ids_titles_and_reads_no_pnu() -> anyhow::Result<()> {
    let (connection, _) = placed(None)?;
    panel(&connection, &building()?)?;
    let (count, json): (i64, String) = connection.query_row(
        "SELECT row_count, documents_json FROM panel_rows WHERE place_id = 'c'",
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
        .execute_batch(
            "SELECT * FROM place_links l JOIN source_documents t ON l.source_pnu = t.pnu"
        )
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
    Ok(())
}

/// The contract names the source's PNU, official, and the lineage methods; a list without either,
/// with the place line declared another stage, inferred or of no version, or without the code pair's
/// method, is refused.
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
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "official", "version": 1, "stage": "place"},
            {"method": "jibun_change", "kind": "official", "version": 1, "stage": "link"}]}),
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "official", "version": 1, "stage": "place"},
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"},
            {"method": "steward", "kind": "official", "version": 1, "stage": "place"}]}),
        serde_json::json!({"link_methods": [
            {"method": "source_pnu", "kind": "official", "version": 1, "stage": "place"},
            {"method": "code_change_official", "kind": "official", "version": 1, "stage": "link"},
            {"method": "steward", "kind": "inferred", "version": 0, "stage": "place"}]}),
    ] {
        assert!(parse_place_methods(&refused).is_err(), "{refused}");
    }
    Ok(())
}

/// A source's own date column is read as a date or as `YYYYMMDD` (§0), before the extraction day.
#[test]
fn a_row_with_a_date_of_its_own_is_placed_as_of_it() -> anyhow::Result<()> {
    let mut dated = building()?;
    dated.source = "dated".to_owned();
    dated.vintage = Some("approval_date_raw".to_owned());
    let (connection, _) = placed_as(&dated, None)?;
    let (source, date): (String, String) = connection.query_row(
        "SELECT source, CAST(vintage_date AS VARCHAR) FROM link_rows WHERE row_key = 't-seoul-day'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((source.as_str(), date.as_str()), ("dated", "2099-01-01"));
    Ok(())
}

/// The contract's sources each name a known recipe the method list holds as an official pnu line;
/// a source named twice, a name that is not plain, an unknown or misdeclared recipe, or an empty
/// document is refused.
#[test]
fn the_sources_are_the_method_lists_place_sources() -> anyhow::Result<()> {
    let first = building()?;
    assert_eq!(first.table, "silver.building_register_title");
    assert_eq!(first.recipe.name, "hub_register_key");
    assert_eq!(first.vintage, None);
    assert_eq!(
        first.document[0],
        ("mgm_bldrgst_pk".to_owned(), "mgm_bldrgst_pk".to_owned())
    );
    let line = serde_json::json!(
        {"method": "hub_register_key", "kind": "official", "version": 1, "stage": "pnu"});
    let entry = serde_json::json!({"source": "a", "table": "silver.a",
        "code": "c", "recipe": "hub_register_key", "vintage": null, "panel": "gold.p",
        "document": [["f", "c"]]});
    let with = |line: serde_json::Value, entries: Vec<serde_json::Value>| serde_json::json!({"link_methods": [line], "place_sources": entries});
    let key = |_: &str| Ok(vec!["k".to_owned(), "c".to_owned()]);
    let parsed = parse_place_sources(&with(line.clone(), vec![entry.clone()]), &key)?;
    assert_eq!(
        parsed[0].row_key,
        ["k", "c"],
        "the key is the table's, in order"
    );
    // A key the table contract does not give, or one of no plain column, is refused.
    assert!(parse_place_sources(
        &with(line.clone(), vec![entry.clone()]),
        &|_| anyhow::bail!("no")
    )
    .is_err());
    assert!(
        parse_place_sources(&with(line.clone(), vec![entry.clone()]), &|_| Ok(vec![])).is_err()
    );
    assert!(
        parse_place_sources(&with(line.clone(), vec![entry.clone()]), &|_| Ok(vec![
            "k; x".to_owned()
        ]))
        .is_err()
    );
    let changed = |field: &str, value: serde_json::Value| {
        let mut changed = entry.clone();
        changed[field] = value;
        changed
    };
    for refused in [
        with(line.clone(), vec![entry.clone(), entry.clone()]),
        with(line.clone(), vec![changed("source", "a; drop".into())]),
        with(line.clone(), vec![changed("table", "a".into())]),
        with(line.clone(), vec![changed("recipe", "unknown".into())]),
        with(
            line.clone(),
            vec![changed("document", serde_json::json!([]))],
        ),
        with(
            line.clone(),
            vec![changed("document", serde_json::json!([["f"]]))],
        ),
        with(
            serde_json::json!({"method": "hub_register_key", "kind": "official", "version": 1,
            "stage": "place"}),
            vec![entry.clone()],
        ),
        with(
            serde_json::json!({"method": "hub_register_key", "kind": "inferred", "version": 1,
            "stage": "pnu"}),
            vec![entry.clone()],
        ),
        with(line, vec![]),
    ] {
        assert!(parse_place_sources(&refused, &key).is_err(), "{refused}");
    }
    Ok(())
}

/// A land source places its own PNU as it is (`pnu_as_given`) as of its reference date, and its
/// panel documents carry that PNU as content only.
#[test]
fn a_land_row_is_placed_by_its_own_pnu_as_of_its_reference_date() -> anyhow::Result<()> {
    let land = place_sources()?
        .into_iter()
        .find(|source| source.source == "land_characteristic")
        .context("the method list names no land characteristic source")?;
    assert_eq!(land.panel, "gold.place_land_panel");
    let connection = connection()?;
    connection.execute_batch(
        "CREATE TABLE silver_land_characteristic (pnu VARCHAR, source_snapshot_id VARCHAR, \
           ingested_at_utc TIMESTAMPTZ, row_state VARCHAR, data_reference_date VARCHAR, \
           land_category VARCHAR, area_m2 DOUBLE, land_use_situation VARCHAR, \
           terrain_height VARCHAR, terrain_shape VARCHAR, road_contact VARCHAR); \
         INSERT INTO silver_land_characteristic VALUES \
           ('9999910200100080000', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '공장용지', 120.5, '공업용', '평지', '정방형', '중로각지'), \
           ('9999910200300080000', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '20990901', \
            '임야', 1.0, NULL, NULL, NULL, NULL), \
           ('99999102001', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, NULL, \
            '대', 1.0, NULL, NULL, NULL, NULL), \
           ('9999910200800080000', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '대', 1.0, NULL, NULL, NULL, NULL);",
    )?;
    load_shared(&connection, &Source::Local, None)?;
    let loaded = load_source(&connection, &Source::Local, Part::Nation, &land)?;
    assert_eq!((loaded.rows, loaded.undated_rows), (4, 1));
    place(&connection, &methods(), &land)?;
    let rows: Placed = connection
        .prepare("SELECT row_key, place_id, method, unresolved_reason FROM link_rows")?
        .query_map([], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?)))
        })?
        .collect::<Result<_, _>>()?;
    assert_eq!(rows["9999910200100080000"], found("c", SOURCE_PNU_METHOD));
    assert_eq!(rows["9999910200300080000"], unresolved("unparsed"));
    assert_eq!(rows["99999102001"], unresolved("unparsed"));
    // A closed ledger's PNU (대장구분 8) is a PNU: no bridge line holds its lot, so it is retired.
    assert_eq!(
        rows["9999910200800080000"],
        unresolved("retired_without_history")
    );
    let (date, rules): (String, String) = connection.query_row(
        "SELECT CAST(vintage_date AS VARCHAR), rules_version FROM link_rows \
         WHERE row_key = '9999910200100080000'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(date, "2099-09-01");
    assert!(rules.ends_with("+pnu_as_given.1"), "{rules}");
    panel(&connection, &land)?;
    let (source, count, json): (String, i64, String) = connection.query_row(
        "SELECT source, row_count, documents_json FROM panel_rows WHERE place_id = 'c'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!((source.as_str(), count), ("land_characteristic", 1));
    let documents: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(documents[0]["source_pnu"], "9999910200100080000");
    assert_eq!(documents[0]["area_m2"], 120.5);
    assert_eq!(documents[0]["method"], SOURCE_PNU_METHOD);
    Ok(())
}

/// A source keyed by its code is read one part at a time, each part's current rows alone: a 시도,
/// and the rows whose code begins with no two digits.
#[test]
fn a_source_keyed_by_its_code_reads_one_part_at_a_time() -> anyhow::Result<()> {
    let land = place_sources()?
        .into_iter()
        .find(|source| source.source == "land_characteristic")
        .context("the method list names no land characteristic source")?;
    let connection = connection()?;
    connection.execute_batch(
        "CREATE TABLE silver_land_characteristic (pnu VARCHAR, source_snapshot_id VARCHAR, \
           ingested_at_utc TIMESTAMPTZ, row_state VARCHAR, data_reference_date VARCHAR, \
           land_category VARCHAR, area_m2 DOUBLE, land_use_situation VARCHAR, \
           terrain_height VARCHAR, terrain_shape VARCHAR, road_contact VARCHAR); \
         INSERT INTO silver_land_characteristic VALUES \
           ('9999910200100080000', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '공장용지', 120.5, NULL, NULL, NULL, NULL), \
           ('9999910200100080000', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '공장용지', 121.5, NULL, NULL, NULL, NULL), \
           ('x9', 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '임야', 1.0, NULL, NULL, NULL, NULL);",
    )?;
    let read = |part| -> anyhow::Result<(u64, u64)> {
        let loaded = load_source(&connection, &Source::Local, part, &land)?;
        Ok((loaded.current_rows, loaded.rows))
    };
    assert_eq!(
        parts(&connection, &Source::Local, &land)?,
        Some((vec!["99".to_owned()], true))
    );
    assert_eq!(parts(&connection, &Source::Local, &building()?)?, None);
    assert_eq!(read(Part::Sido("99"))?, (2, 1));
    assert_eq!(read(Part::NoSido)?, (1, 1));
    assert_eq!(read(Part::Sido("98"))?, (0, 0));
    assert_eq!(read(Part::Nation)?, (3, 2));
    // The view that narrowed a part is gone: the table reads whole again.
    let rows: i64 = connection.query_row(
        "SELECT count(*) FROM silver_land_characteristic",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(rows, 3);
    Ok(())
}

/// 실거래 is keyed by its deal and keeps no ties, so a key has one current row and a national run
/// places it one 시도 at a time; the building title keeps ties under a key that is not its code.
#[test]
fn a_source_with_one_current_row_a_key_splits_by_sido() -> anyhow::Result<()> {
    let sources = place_sources()?;
    let named = |name: &str| {
        sources
            .iter()
            .find(|source| source.source == name)
            .with_context(|| format!("the method list names no {name} source"))
    };
    assert!(named("real_transaction")?.splits_by_sido()?);
    assert!(named("land_characteristic")?.splits_by_sido()?);
    assert!(!building()?.splits_by_sido()?);
    Ok(())
}

#[test]
fn every_source_names_columns_its_silver_table_declares() -> anyhow::Result<()> {
    let tables = lakehouse_domain::industrial_complex_lakehouse_contracts();
    let table = |name: &str| tables.iter().find(|table| table.table_name == name);
    for source in place_sources()? {
        let silver =
            table(&source.table).with_context(|| format!("{} is no table", source.table))?;
        let declared = |column: &str| silver.columns.iter().any(|each| each.name == column);
        let mut named: Vec<&str> = source.row_key.iter().map(String::as_str).collect();
        named.push(source.code.as_str());
        named.extend(source.vintage.as_deref());
        named.extend(source.document.iter().map(|(_, column)| column.as_str()));
        for column in named {
            assert!(
                declared(column),
                "{}: {} has no column {column}",
                source.source,
                source.table
            );
        }
        assert!(
            table(&source.panel).is_some(),
            "{}: {} is no table",
            source.source,
            source.panel
        );
    }
    Ok(())
}

/// A source keyed by more than its code joins its key columns, places a key once, and keeps every
/// current row of a key as a document: the transfer history repeats a key within a release (its
/// contract keeps ties), so both lines reach the panel.
#[test]
fn a_key_of_several_columns_is_placed_once_and_each_tied_row_is_a_document() -> anyhow::Result<()> {
    let history = place_sources()?
        .into_iter()
        .find(|source| source.source == "land_transfer_history")
        .context("the method list names no transfer history source")?;
    assert_eq!(history.row_key, ["pnu", "transfer_history_seq"]);
    let connection = connection()?;
    connection.execute_batch(
        "CREATE TABLE silver_land_transfer_history (pnu VARCHAR, transfer_history_seq BIGINT, \
           source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMPTZ, row_state VARCHAR, \
           data_reference_date VARCHAR, parcel_history_seq VARCHAR, reason_code VARCHAR, reason VARCHAR, \
           moved_at VARCHAR, erased_at VARCHAR, land_category VARCHAR, area_m2 DOUBLE, closure_seq VARCHAR); \
         INSERT INTO silver_land_transfer_history VALUES \
           ('9999910200100080000', 1, 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '2', '20', '분할', '2099-01-02', NULL, '대', 10.0, NULL), \
           ('9999910200100080000', 1, 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '1', '10', '신규등록', '2099-01-01', NULL, '대', 20.0, NULL), \
           ('9999910200100080000', 2, 's', TIMESTAMPTZ '2099-12-01 00:00:00+00', NULL, '2099-09-01', \
            '1', '30', '지목변경', '2099-03-01', NULL, '공장용지', 10.0, NULL);",
    )?;
    load_shared(&connection, &Source::Local, None)?;
    assert_eq!(
        parts(&connection, &Source::Local, &history)?,
        Some((vec!["99".to_owned()], false)),
        "its code is a key column, so a key lies in one 시도"
    );
    let loaded = load_source(&connection, &Source::Local, Part::Sido("99"), &history)?;
    assert_eq!(
        (loaded.current_rows, loaded.rows, loaded.tied_keys),
        (3, 2, 1)
    );
    place(&connection, &methods(), &history)?;
    let keys: Vec<String> = connection
        .prepare("SELECT row_key FROM link_rows ORDER BY row_key")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(keys, ["9999910200100080000/1", "9999910200100080000/2"]);
    panel(&connection, &history)?;
    let (count, json): (i64, String) = connection.query_row(
        "SELECT row_count, documents_json FROM panel_rows WHERE place_id = 'c'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(count, 3, "every current row is a document");
    let documents: serde_json::Value = serde_json::from_str(&json)?;
    let lines: Vec<(Option<i64>, Option<&str>)> = documents
        .as_array()
        .context("a list")?
        .iter()
        .map(|document| {
            (
                document["history_seq"].as_i64(),
                document["parcel_history_seq"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (Some(1), Some("1")),
            (Some(1), Some("2")),
            (Some(2), Some("1"))
        ],
        "by key, then by document"
    );
    Ok(())
}
