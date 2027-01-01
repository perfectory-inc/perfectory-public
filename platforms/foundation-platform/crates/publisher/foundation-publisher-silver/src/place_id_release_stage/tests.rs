//! The release rules on synthetic inputs (PNUs and codes under `99999`), the cases of
//! `test_parcel_place_id_release_spark.py` and `test_place_id_release.py`: an id's newest row, a
//! closed period, an open PNU carried under its current code, a merge's code two ids would take, an
//! id whose code moved, an undated row, the served editions only, and the admin unit's snapshots
//! and pairs. The PNUs are of the reserved range, one 시도: an id that moved 시도 is the takeover
//! verdict's to judge, on real data, as is the rest against the Spark job.

use std::collections::{BTreeMap, BTreeSet};

use duckdb::Connection;

use super::*;
use crate::parcel_registry_stage::ID_RULES_VERSION;

const SERVED: &str = "synthetic__parcel-209906";
const LATER: &str = "synthetic__parcel-209909";

/// One registry row: (`parcel_id`, pnu, status, `valid_from`, `valid_to`, `redirect_to`, recorded,
/// `to_snapshot_id`).
type RegistryRow = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    &'static str,
    &'static str,
);

const T0: &str = "2099-05-01 00:00:00+00";
const T1: &str = "2099-06-01 00:00:00+00";
const T2: &str = "2099-09-01 00:00:00+00";
const T3: &str = "2099-10-01 00:00:00+00";

/// The Spark test's rows, and a row of an edition the served one does not hold yet.
const ROWS: &[RegistryRow] = &[
    (
        "a",
        "9999910200100070000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "b",
        "9999910200100080000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "b",
        "9999910200100080000",
        "historic",
        Some("2099-06-01"),
        Some("2099-09-01"),
        None,
        T2,
        SERVED,
    ),
    (
        "b",
        "9999910200100090000",
        "current",
        Some("2099-09-01"),
        None,
        None,
        T2,
        SERVED,
    ),
    (
        "c",
        "9999910300100070000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "d",
        "9999910400100070000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "e",
        "9999910500100010000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "e",
        "9999910500100010000",
        "redirected",
        Some("2099-09-01"),
        None,
        Some("a"),
        T2,
        SERVED,
    ),
    // An id whose code later moved keeps the region that issued it (the reserved range holds one
    // 시도, so the move across 시도 the rule is for is the verdict's to judge on real data).
    (
        "m",
        "9999910600100010000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "m",
        "9999910600100010000",
        "historic",
        Some("2099-06-01"),
        Some("2099-09-01"),
        None,
        T2,
        SERVED,
    ),
    (
        "m",
        "9999920600100010000",
        "current",
        Some("2099-09-01"),
        None,
        None,
        T2,
        SERVED,
    ),
    // A row without a date sorts after the dated ones: its id's region is the dated row's.
    (
        "n",
        "9999930700100010000",
        "historic",
        None,
        None,
        None,
        T1,
        SERVED,
    ),
    (
        "n",
        "9999910700100010000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ),
    // Not served yet: the release does not read it.
    (
        "a",
        "9999910200100070000",
        "historic",
        Some("2099-06-01"),
        Some("2099-10-01"),
        None,
        T2,
        LATER,
    ),
];

/// The Spark test's crosswalk: two code changes, and a merge of two old dongs into one.
const PAIRS: &[(&str, &str)] = &[
    ("9999910200", "9999920200"),
    ("9999910300", "9999920300"),
    ("9999910400", "9999920300"),
];

fn text(value: Option<&str>) -> String {
    value.map_or_else(|| "NULL".to_owned(), |value| format!("'{value}'"))
}

fn connection(rows: &[RegistryRow], pairs: &[(&str, &str)]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE silver_parcel_registry (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, \
           valid_from VARCHAR, valid_to VARCHAR, redirect_to VARCHAR, method VARCHAR, \
           to_snapshot_id VARCHAR, id_rules_version VARCHAR, derivation_run_id VARCHAR, \
           recorded_at_utc TIMESTAMPTZ); \
         CREATE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, \
           new_code VARCHAR, level VARCHAR, effective_date DATE, source VARCHAR); \
         CREATE TABLE silver_parcel_lineage (predecessor_pnu VARCHAR, successor_pnu VARCHAR, relation VARCHAR, \
           grade VARCHAR, evidence_kind VARCHAR, effective_date VARCHAR, from_snapshot_id VARCHAR, \
           to_snapshot_id VARCHAR, derivation_run_id VARCHAR); \
         CREATE TABLE silver_parcel_lineage_run AS SELECT 'before' AS from_snapshot_id, \
           'after' AS to_snapshot_id, '99' AS sido, 'run' AS derivation_run_id, 0 AS row_count, \
           TIMESTAMP '2099-06-01' AS derived_at_utc, 'marker' AS marker_id; \
         CREATE TABLE silver_land_forest_register (pnu VARCHAR, data_reference_date VARCHAR, \
           source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR); \
         CREATE TABLE silver_land_transfer (pnu VARCHAR, transfer_history_seq VARCHAR, reason_code VARCHAR, \
           moved_at VARCHAR, data_reference_date VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, \
           row_state VARCHAR);",
    )?;
    for (id, pnu, status, from, to, redirect, recorded, snapshot) in rows {
        connection.execute_batch(&format!(
            "INSERT INTO silver_parcel_registry (parcel_id, pnu, status, valid_from, valid_to, \
             redirect_to, to_snapshot_id, id_rules_version, derivation_run_id, recorded_at_utc) \
             VALUES ('{id}', '{pnu}', '{status}', {}, {}, {}, '{snapshot}', '{ID_RULES_VERSION}', 'run', TIMESTAMPTZ '{recorded}');",
            text(*from),
            text(*to),
            text(*redirect)
        ))?;
    }
    for (old, new) in pairs {
        connection.execute_batch(&format!(
            "INSERT INTO silver_legal_dong_code_change VALUES ('pair', '{old}', '{new}', \
             'dong', DATE '2099-07-01', 'synthetic');"
        ))?;
    }
    Ok(connection)
}

type Registry = BTreeMap<String, (String, String, Option<String>, Option<String>)>;
type Bridge = BTreeMap<(String, String), (Option<String>, Option<String>)>;

/// The parcel unit's release: each id's (scope, status, current code, redirect), and each (id, code)
/// period.
fn parcel_release(
    rows: &[RegistryRow],
    pairs: &[(&str, &str)],
) -> anyhow::Result<(Registry, Bridge)> {
    release_of(&connection(rows, pairs)?)
}

/// `silver_legal_dong_code_current` as the pairing lane computes it from the change table
/// (`code_current_compute`), as of `today`.
#[allow(clippy::literal_string_with_formatting_args)] // `{today}` and the table name are the SQL's placeholders.
fn compute_code_current(connection: &Connection, today: &str) -> anyhow::Result<()> {
    use crate::legal_dong_code_change_stage::code_current_compute;
    connection.execute_batch(&format!(
        "{}\nCREATE OR REPLACE TABLE silver_legal_dong_code_current AS SELECT * FROM code_current;",
        code_current_compute()
            .replace(
                "{silver.legal_dong_code_change}",
                "silver_legal_dong_code_change"
            )
            .replace("{today}", today)
    ))?;
    Ok(())
}

/// The parcel unit's release over the inputs `connection` holds.
fn release_of(connection: &Connection) -> anyhow::Result<(Registry, Bridge)> {
    // As of a day after every synthetic change (they take effect in 2099).
    compute_code_current(
        connection,
        crate::legal_dong_code_change_stage::EVERY_RECORDED_DAY,
    )?;
    load_remap(connection, &Source::Local)?;
    create_built(connection)?;
    let dir = tempfile::tempdir()?;
    let regions = load_parcel_rows(connection, &Source::Local, &[SERVED.to_owned()], dir.path())?;
    load_former_numbers(connection, &Source::Local)?;
    create_number_lines(connection)?;
    for scope in regions.keys() {
        build_parcel_scope(connection, scope)?;
        add_number_lines(connection)?;
    }
    let registry = connection
        .prepare("SELECT place_id, scope, status, current_code, redirect_to FROM built_registry WHERE unit = 'parcel'")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, (row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))
        })?
        .collect::<Result<Registry, _>>()?;
    let bridge = connection
        .prepare(
            "SELECT place_id, code, valid_from, valid_to FROM built_bridge WHERE unit = 'parcel'",
        )?
        .query_map([], |row| {
            Ok((
                (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                (row.get(2)?, row.get(3)?),
            ))
        })?
        .collect::<Result<Bridge, _>>()?;
    Ok((registry, bridge))
}

#[test]
fn the_registry_is_each_ids_newest_row_of_the_served_editions() -> anyhow::Result<()> {
    let (registry, _) = parcel_release(ROWS, &[])?;
    assert_eq!(
        registry["b"],
        (
            "99".to_owned(),
            "current".to_owned(),
            Some("9999910200100090000".to_owned()),
            None
        )
    );
    assert_eq!(
        registry["e"],
        (
            "99".to_owned(),
            "redirected".to_owned(),
            None,
            Some("a".to_owned())
        )
    );
    // `a`'s historic row is of an edition the served one does not hold.
    assert_eq!(registry["a"].1, "current");
    Ok(())
}

#[test]
fn an_ids_region_is_the_one_its_first_dated_row_names() -> anyhow::Result<()> {
    let (registry, _) = parcel_release(ROWS, PAIRS)?;
    assert_eq!(
        registry["m"],
        (
            "99".to_owned(),
            "current".to_owned(),
            Some("9999920600100010000".to_owned()),
            None
        )
    );
    assert_eq!(registry["n"].0, "99");
    assert!(registry.values().all(|(scope, ..)| scope == "99"));
    Ok(())
}

#[test]
fn the_bridge_closes_a_period_and_carries_an_open_pnu_under_its_current_code() -> anyhow::Result<()>
{
    let (_, bridge) = parcel_release(ROWS, PAIRS)?;
    let pair = |id: &str, code: &str| (id.to_owned(), code.to_owned());
    assert_eq!(
        bridge[&pair("b", "9999910200100080000")],
        (Some("2099-06-01".to_owned()), Some("2099-09-01".to_owned()))
    );
    // The open PNU under a superseded code closes on the day the change took effect, and its
    // current code opens that day under the same id (PR 3).
    assert_eq!(
        bridge[&pair("a", "9999910200100070000")],
        (Some("2099-06-01".to_owned()), Some("2099-07-01".to_owned()))
    );
    assert_eq!(
        bridge[&pair("a", "9999920200100070000")],
        (Some("2099-07-01".to_owned()), None)
    );
    // A period opened after the change closes the day it opened: the current code holds it from
    // then (the day a period closes is the day the next opens).
    assert_eq!(
        bridge[&pair("b", "9999910200100090000")],
        (Some("2099-09-01".to_owned()), Some("2099-09-01".to_owned()))
    );
    assert_eq!(
        bridge[&pair("b", "9999920200100090000")],
        (Some("2099-09-01".to_owned()), None)
    );
    assert!(bridge
        .values()
        .all(|(from, _)| from.as_deref() != Some(PAIR_SOURCE)));
    // So is a closed one: the lot had that number from the change until its period closed.
    assert_eq!(
        bridge[&pair("b", "9999920200100080000")],
        (Some("2099-07-01".to_owned()), Some("2099-09-01".to_owned()))
    );
    // Two merged old dongs with the same lot would give one new code two ids: neither is bridged.
    assert!(bridge.keys().all(|(_, code)| code != "9999920300100070000"));
    // A redirected id's period is that of the id it was redirected to.
    assert_eq!(
        bridge[&pair("a", "9999910500100010000")],
        (Some("2099-06-01".to_owned()), None)
    );
    assert_eq!(
        bridge[&pair("e", "9999910500100010000")],
        (Some("2099-06-01".to_owned()), Some("2099-06-01".to_owned()))
    );
    Ok(())
}

/// A lot that ended, came back under a fresh id, and was then found to be the first: every number either id had is the
/// first's, from the day it had it. Undone, each id has its own again.
#[test]
fn what_a_redirected_id_held_is_the_first_ids_until_it_is_undone() -> anyhow::Result<()> {
    let (old, new) = ("9999910900100010000", "9999910900100020000");
    let (first, second, third) = (Some("2099-06-01"), Some("2099-07-01"), Some("2099-09-01"));
    let mut rows = vec![
        ("o", old, "current", first, None, None, T0, SERVED),
        ("o", old, "historic", None, second, None, T1, SERVED),
        ("n", new, "current", second, None, None, T1, SERVED),
        ("n", new, "redirected", third, None, Some("o"), T2, SERVED),
        ("o", new, "current", third, None, None, T2, SERVED),
    ];
    let day = |day: Option<&str>| day.map(str::to_owned);
    let pair = |id: &str, code: &str| (id.to_owned(), code.to_owned());
    let (registry, bridge) = parcel_release(&rows, &[])?;
    assert_eq!(registry["o"].1, "current");
    assert_eq!(registry["o"].2.as_deref(), Some(new));
    assert_eq!(registry["n"].1, "redirected");
    assert_eq!(registry["n"].3.as_deref(), Some("o"));
    assert_eq!(
        bridge.into_iter().collect::<Vec<_>>(),
        [
            (pair("n", new), (day(second), day(second))),
            (pair("o", old), (day(first), day(second))),
            (pair("o", new), (day(second), None)),
        ]
    );
    let undone = Some("2099-10-01");
    rows.push(("n", new, "current", undone, None, None, T3, SERVED));
    rows.push(("o", new, "historic", None, undone, None, T3, SERVED));
    let (registry, bridge) = parcel_release(&rows, &[])?;
    assert_eq!(registry["o"].1, "historic");
    assert_eq!(registry["n"].1, "current");
    assert_eq!(bridge[&pair("n", new)], (day(second), None));
    assert_eq!(bridge[&pair("o", new)], (day(third), day(undone)));
    Ok(())
}

/// Every number a standing place has held finds it under the dong it was born in; a number whose
/// last holder is gone finds none, also when a standing place held it before.
#[test]
fn a_number_finds_the_last_place_that_held_it_while_that_place_stands() -> anyhow::Result<()> {
    let of = |id, pnu, status, from, to, recorded| {
        (id, pnu, status, Some(from), to, None, recorded, SERVED)
    };
    let mut rows = ROWS.to_vec();
    rows.extend([
        // `b`'s old number, taken by `x`, which is gone since.
        of(
            "x",
            "9999910200100080000",
            "current",
            "2099-09-02",
            None,
            T2,
        ),
        of(
            "x",
            "9999910200100080000",
            "historic",
            "2099-09-02",
            Some("2099-09-03"),
            "2099-10-01 00:00:00+00",
        ),
    ]);
    let connection = connection(&rows, PAIRS)?;
    release_of(&connection)?;
    assert_eq!(number_sidos(&connection)?, ["99"]);
    build_numbers(&connection, "99")?;
    let numbers = connection
        .prepare("SELECT pnu, place_id, place_unit FROM built_number")?
        .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
        .collect::<Result<BTreeMap<String, (String, String)>, _>>()?;
    let found = |id: &str, unit: &str| Some((id.to_owned(), unit.to_owned()));
    for (pnu, place) in [
        ("9999910200100070000", found("a", "9999910200")),
        ("9999920200100070000", found("a", "9999910200")),
        ("9999910200100090000", found("b", "9999910200")),
        ("9999920200100090000", found("b", "9999910200")),
        ("9999910200100080000", None),
        // `e` was found to be `a`.
        ("9999910500100010000", found("a", "9999910200")),
    ] {
        assert_eq!(numbers.get(pnu).cloned(), place, "{pnu}");
    }
    Ok(())
}

/// A number the last release answers is neither lost nor given to another place while the place it
/// answered still held it; a place redirected there, and a number whose period had ended, are.
#[test]
fn a_number_keeps_its_place_unless_the_registry_says_why() -> anyhow::Result<()> {
    let connection = connection(&[], &[])?;
    let check = |former: &str, built: &str, redirects: &str| -> anyhow::Result<()> {
        create_number_lines(&connection)?;
        let put = |table: &str, rows: &str| {
            if rows.is_empty() {
                return String::new();
            }
            format!("INSERT INTO {table} VALUES {rows};")
        };
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE former_lines (pnu VARCHAR, place_id VARCHAR, valid_to VARCHAR);\
             {} {} {}",
            put("former_lines", former),
            put("number_lines", built),
            put("place_redirects", redirects),
        ))?;
        ensure_numbers_keep_their_places(&connection)
    };
    let refused = |outcome: anyhow::Result<()>| outcome.err().map(|error| error.to_string());
    let held = "('9999910200100070000', 'a', NULL)";
    let by = |place: &str| format!("('9999910200100070000', '{place}', '9999910200', NULL, TRUE)");
    check(held, &by("a"), "")?;
    let moved = refused(check(held, &by("b"), "")).context("a moved number passed")?;
    assert!(moved.contains("1 moved of 시도 99"), "{moved}");
    let lost = refused(check(held, "", "")).context("a lost number passed")?;
    assert!(lost.contains("1 lost of 시도 99"), "{lost}");
    check(held, &by("b"), "('a', 'b')")?;
    // The place had left the number: it may be another's now, and may not be forgotten.
    let left = "('9999910200100070000', 'a', '2099-06-01')";
    check(left, &by("b"), "")?;
    assert!(refused(check(left, "", "")).is_some());
    Ok(())
}

/// A release of a later edition left `x`, a place of a region the served edition has none of, on a
/// number `a` holds and on one nobody else does. The build that follows makes that region empty, so
/// both lines are taken back, and is not held to either.
#[test]
fn what_a_release_of_a_later_edition_left_is_taken_back() -> anyhow::Result<()> {
    let connection = connection(ROWS, PAIRS)?;
    let bridge = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name)
        .context("no contract for the bridge")?;
    crate::duckdb_parquet_stage::create_contract_table(&connection, bridge, "bridge")?;
    release_of(&connection)?;
    connection.execute_batch(
        "INSERT INTO bridge BY NAME SELECT *, 10 AS version_seq FROM built_bridge; \
         INSERT INTO bridge BY NAME SELECT 'parcel' AS unit, '98' AS scope, 'x' AS place_id, code, \
           '2099-09-01' AS valid_from, 11 AS version_seq \
           FROM (VALUES ('9999910200100070000'), ('9999910200100990000')) AS t(code); \
         CREATE OR REPLACE VIEW registry_rows AS SELECT *, '99' AS scope FROM silver_parcel_registry;",
    )?;
    assert_eq!(regions_held(&connection, "bridge")?, ["98", "99"]);
    create_built(&connection)?;
    build_parcel_scope(&connection, "98")?;
    assert_eq!(built_counts(&connection)?, (0, 0));

    load_former_lines(&connection, bridge, "bridge", 12, &[])?;
    let refused = ensure_numbers_keep_their_places(&connection)
        .err()
        .context("a number was forgotten")?;
    assert!(
        refused.to_string().contains("1 lost of 시도 99"),
        "{refused}"
    );
    load_former_lines(&connection, bridge, "bridge", 12, &[11])?;
    ensure_numbers_keep_their_places(&connection)
}

/// Two places at one number refuse the build; one that left it does not.
#[test]
fn a_number_has_one_place_at_a_time() -> anyhow::Result<()> {
    let connection = connection(&[], &[])?;
    let check = |second: &str| -> anyhow::Result<()> {
        create_number_lines(&connection)?;
        connection.execute_batch(&format!(
            "INSERT INTO number_lines VALUES \
               ('9999910200100070000', 'a', '9999910200', NULL, TRUE), \
               ('9999910200100070000', 'b', '9999910200', {second}, TRUE);"
        ))?;
        ensure_numbers_have_one_place(&connection)
    };
    check("'2099-06-01'")?;
    let refused = check("NULL").err().context("two places passed")?;
    assert!(
        refused.to_string().contains("hold 1 numbers of 시도 99"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_number_retired_before_the_first_edition_finds_the_place_official_links_lead_to(
) -> anyhow::Result<()> {
    let connection = connection(ROWS, PAIRS)?;
    let of_a = "9999910200100070000";
    let of_b = "9999910200100090000";
    let of_c = "9999910300100070000";
    let of_d = "9999910400100070000";
    let of_e = "9999910500100010000";
    for (old, new, grade, day) in [
        // Two changes, the first of a number no table we hold names: both lead to `a`.
        (
            "9999910600100080000",
            "9999910600100020000",
            "official",
            "19910301",
        ),
        ("9999910600100020000", of_a, "official", "1998-05-01"),
        // Two numbers made into one, and one made into two: neither is one parcel under another number.
        ("9999910600100030000", of_b, "official", "1998-05-01"),
        ("9999910600100040000", of_b, "official", "1998-05-01"),
        ("9999910600100050000", of_b, "official", "1998-05-01"),
        ("9999910600100050000", of_e, "official", "1998-05-01"),
        ("9999910600100060000", of_c, "inferred", "1998-05-01"),
        // Under a code superseded since; the ledger held it only before the change.
        ("9999910400100080000", of_d, "official", "2098-05-01"),
        // The ledger holds it today: another lot was given the number.
        ("9999910600100070000", of_c, "official", "1998-05-01"),
        // Recorded again under the code in force: the lot had the number under the one before.
        (
            "9999920200100060000",
            "9999920200100090000",
            "official",
            "1998-05-01",
        ),
        // The number the lot had then, and the one of today, are another lot's in the ledger.
        (
            "9999920200100050000",
            "9999920200100060000",
            "official",
            "1997-05-01",
        ),
        (
            "9999920200100040000",
            "9999920200100050000",
            "official",
            "1996-05-01",
        ),
        // Two 동 were made into this one, and each may have had a lot of the number.
        (
            "9999920300100060000",
            "9999910400100080000",
            "official",
            "1998-05-01",
        ),
    ] {
        connection.execute_batch(&format!(
            "INSERT INTO silver_parcel_lineage VALUES ('{old}', '{new}', 'parcel_number_change', '{grade}', \
             'parcel_number_change', '{day}', 'before', 'after', 'run');"
        ))?;
    }
    connection.execute_batch(
        "INSERT INTO silver_land_forest_register VALUES \
           ('9999910400100080000', '2098-04-01', 's1', TIMESTAMP '2098-04-02', NULL), \
           ('9999910600100070000', '2099-05-01', 's2', TIMESTAMP '2099-05-02', NULL), \
           ('9999910200100050000', '2099-05-01', 's2', TIMESTAMP '2099-05-02', NULL), \
           ('9999920200100040000', '2099-05-01', 's2', TIMESTAMP '2099-05-02', NULL);",
    )?;
    let (_, bridge) = release_of(&connection)?;
    let former: Vec<(&str, &str, Option<&str>)> = bridge
        .iter()
        .filter(|(_, (from, _))| from.as_deref() == Some(PLACE_ID_BRIDGE_UNKNOWN_START))
        .map(|((id, code), (_, to))| (id.as_str(), code.as_str(), to.as_deref()))
        .collect();
    assert_eq!(
        former,
        [
            ("a", "9999910600100020000", Some("1998-05-01")),
            ("a", "9999910600100080000", Some("1991-03-01")),
            ("b", "9999910200100060000", Some("1998-05-01")),
            ("b", "9999920200100050000", Some("1997-05-01")),
            ("b", "9999920200100060000", Some("1998-05-01")),
            ("d", "9999910400100080000", Some("2098-05-01")),
            ("d", "9999920300100060000", Some("1998-05-01")),
            ("d", "9999920300100080000", Some("2098-05-01")),
        ]
    );
    // The place stays in the unit it was born in, and the old number finds it there.
    build_numbers(&connection, "99")?;
    let (place, unit): (String, String) = connection.query_row(
        "SELECT place_id, place_unit FROM built_number WHERE pnu = '9999910600100080000'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((place.as_str(), unit.as_str()), ("a", "9999910200"));
    Ok(())
}

#[test]
fn a_former_number_is_followed_only_while_both_ends_stay_one_lot() -> anyhow::Result<()> {
    let (old, new, new_now) = (
        "9999910600100080000",
        "9999910200100070000",
        "9999920200100070000",
    );
    for (pnu, reason, day, followed) in [
        (old, "11", "1998-05-01", true),
        (new, "20", "1998-04-30", true),
        (new, "40", "1999-01-01", true),
        // Split the day it was renumbered: `new` is one piece of the old lot.
        (new, "20", "1998-05-01", false),
        (new_now, "30", "2001-01-01", false),
        (old, "20", "1998-05-01", false),
        // Given to another lot since, which only a renaming does not say.
        (old, "40", "2001-01-01", false),
        (old, "50", "2001-01-01", true),
    ] {
        let connection = connection(ROWS, PAIRS)?;
        connection.execute_batch(&format!(
            "INSERT INTO silver_parcel_lineage VALUES ('{old}', '{new}', 'registration_conversion', 'official', \
               'registration_conversion', '1998-05-01', 'before', 'after', 'run'); \
             INSERT INTO silver_land_transfer (pnu, transfer_history_seq, reason_code, moved_at) \
               VALUES ('{pnu}', '1', '{reason}', '{day}');"
        ))?;
        let (_, bridge) = release_of(&connection)?;
        assert_eq!(
            bridge.contains_key(&("a".to_owned(), old.to_owned())),
            followed,
            "{pnu} {reason} {day}"
        );
    }
    Ok(())
}

/// Each parcel bridge line's method, by (id, code).
fn methods(connection: &Connection) -> anyhow::Result<BTreeMap<(String, String), Option<String>>> {
    Ok(connection
        .prepare("SELECT place_id, code, method FROM built_bridge WHERE unit = 'parcel'")?
        .query_map([], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn two_records_of_one_day_give_one_method_in_either_order() -> anyhow::Result<()> {
    let (old, new) = ("9999910600100080000", "9999910200100070000");
    let of_day = ["jibun_change", "registration_conversion"];
    for records in [of_day, [of_day[1], of_day[0]]] {
        let connection = connection(ROWS, PAIRS)?;
        for record in records {
            connection.execute_batch(&format!(
                "INSERT INTO silver_parcel_lineage VALUES ('{old}', '{new}', '{record}', 'official', '{record}', \
                   '1998-05-01', 'before', 'after', 'run');"
            ))?;
        }
        release_of(&connection)?;
        assert_eq!(
            methods(&connection)?[&("a".to_owned(), old.to_owned())].as_deref(),
            Some("registration_conversion"),
            "{records:?}"
        );
    }
    Ok(())
}

#[test]
fn a_carried_line_names_the_code_change_and_the_id_holds_its_official_code() -> anyhow::Result<()> {
    let connection = connection(ROWS, PAIRS)?;
    let (registry, _) = release_of(&connection)?;
    let methods = methods(&connection)?;
    let line = |id: &str, code: &str| methods[&(id.to_owned(), code.to_owned())].clone();
    assert_eq!(
        line("a", "9999920200100070000"),
        Some(CODE_CHANGE_METHOD.to_owned())
    );
    assert_eq!(line("a", "9999910200100070000"), None);
    assert_eq!(registry["a"].2.as_deref(), Some("9999920200100070000"));
    assert_eq!(registry["b"].2.as_deref(), Some("9999920200100090000"));
    // A merge's code two ids would take carries neither: they keep their own codes.
    assert_eq!(registry["c"].2.as_deref(), Some("9999910300100070000"));
    Ok(())
}

/// A period the registry opened when a lineage link carried the id names that link's method; a
/// period of an id issued for its PNU names none.
#[test]
fn a_carried_period_names_the_method_of_the_link_that_carried_it() -> anyhow::Result<()> {
    let connection = connection(ROWS, &[])?;
    connection.execute_batch(
        "UPDATE silver_parcel_registry SET method = 'jibun_change' \
         WHERE parcel_id = 'b' AND pnu = '9999910200100090000' AND status = 'current';",
    )?;
    release_of(&connection)?;
    let methods = methods(&connection)?;
    let line = |id: &str, code: &str| methods[&(id.to_owned(), code.to_owned())].clone();
    assert_eq!(
        line("b", "9999910200100090000"),
        Some("jibun_change".to_owned())
    );
    assert_eq!(line("b", "9999910200100080000"), None);
    assert_eq!(line("a", "9999910200100070000"), None);
    Ok(())
}

/// The registry read at a snapshot written before its contract had `method` names no method.
#[test]
fn a_registry_written_before_its_method_column_is_read() -> anyhow::Result<()> {
    let connection = connection(ROWS, &[])?;
    let with_column = release_of(&connection)?;
    connection.execute_batch("ALTER TABLE silver_parcel_registry DROP COLUMN method;")?;
    assert_eq!(release_of(&connection)?, with_column);
    assert_eq!(
        methods(&connection)?[&("b".to_owned(), "9999910200100090000".to_owned())],
        None
    );
    Ok(())
}

#[test]
fn a_change_in_yyyymmdd_and_one_without_a_day_are_read_as_recorded() -> anyhow::Result<()> {
    let connection = connection(ROWS, &[])?;
    connection.execute_batch(
        "ALTER TABLE silver_legal_dong_code_change ALTER effective_date TYPE VARCHAR; \
         INSERT INTO silver_legal_dong_code_change VALUES \
           ('pair', '9999910200', '9999920200', 'dong', '20990701', 'synthetic'), \
           ('pair', '9999910700', '9999920700', 'dong', NULL, 'synthetic');",
    )?;
    let (registry, bridge) = release_of(&connection)?;
    let pair = |id: &str, code: &str| (id.to_owned(), code.to_owned());
    assert_eq!(
        bridge[&pair("a", "9999920200100070000")],
        (Some("2099-07-01".to_owned()), None)
    );
    // No day: the line opens with the superseded period, which stays open; the id keeps its code.
    assert_eq!(
        bridge[&pair("n", "9999920700100010000")],
        (Some("2099-06-01".to_owned()), None)
    );
    assert_eq!(
        bridge[&pair("n", "9999910700100010000")],
        (Some("2099-06-01".to_owned()), None)
    );
    assert_eq!(registry["n"].2.as_deref(), Some("9999910700100010000"));
    Ok(())
}

#[test]
fn a_code_a_period_holds_already_is_not_carried_again() -> anyhow::Result<()> {
    let mut rows = ROWS.to_vec();
    rows.push((
        "z",
        "9999920200100070000",
        "current",
        Some("2099-06-01"),
        None,
        None,
        T1,
        SERVED,
    ));
    let (_, bridge) = parcel_release(&rows, PAIRS)?;
    let holders: BTreeSet<&str> = bridge
        .keys()
        .filter(|(_, code)| code == "9999920200100070000")
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(holders, BTreeSet::from(["z"]));
    Ok(())
}

#[test]
fn without_pairs_the_bridge_is_the_periods() -> anyhow::Result<()> {
    let (_, bridge) = parcel_release(ROWS, &[])?;
    assert!(bridge
        .values()
        .all(|(from, _)| from.as_deref() != Some(PAIR_SOURCE)));
    // Nine periods, and the number the redirected id was given.
    assert_eq!(bridge.len(), 10);
    Ok(())
}

fn units(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(id, code)| ((*id).to_owned(), (*code).to_owned()))
        .collect()
}

#[test]
fn the_admin_release_tells_renumbered_added_and_retired_apart() {
    let snapshots = vec![
        (
            "209906".to_owned(),
            units(&[
                ("a", "9999910100"),
                ("b", "9999910200"),
                ("c", "9999910300"),
            ]),
        ),
        (
            "209909".to_owned(),
            units(&[
                ("a", "9999920100"),
                ("b", "9999910200"),
                ("d", "9999910400"),
            ]),
        ),
    ];
    let (registry, bridge) = admin_release(&snapshots, &BTreeMap::new(), &BTreeSet::new());
    let status: BTreeMap<_, _> = registry
        .iter()
        .map(|[id, status, ..]| {
            (
                id.clone().unwrap_or_default(),
                status.clone().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        status,
        BTreeMap::from([
            ("a".to_owned(), "current".to_owned()),
            ("b".to_owned(), "current".to_owned()),
            ("c".to_owned(), "historic".to_owned()),
            ("d".to_owned(), "current".to_owned()),
        ])
    );
    assert!(bridge.contains(&[
        Some("a".to_owned()),
        Some("9999910100".to_owned()),
        Some("209906".to_owned()),
        Some("209909".to_owned())
    ]));
    assert!(bridge.contains(&[
        Some("a".to_owned()),
        Some("9999920100".to_owned()),
        Some("209909".to_owned()),
        None
    ]));
    assert!(bridge.contains(&[
        Some("c".to_owned()),
        Some("9999910300".to_owned()),
        Some("209906".to_owned()),
        Some("209909".to_owned())
    ]));
}

#[test]
fn an_old_code_the_snapshots_never_carried_bridges_to_its_successor_unless_ambiguous_or_served() {
    let snapshots = vec![("209906".to_owned(), units(&[("a", "9999920100")]))];
    let remap = BTreeMap::from([("9999910100".to_owned(), "9999920100".to_owned())]);
    let (_, bridge) = admin_release(&snapshots, &remap, &BTreeSet::new());
    assert!(bridge.contains(&[
        Some("a".to_owned()),
        Some("9999910100".to_owned()),
        Some(PAIR_SOURCE.to_owned()),
        Some(PAIR_SOURCE.to_owned())
    ]));
    let (_, split) = admin_release(
        &snapshots,
        &remap,
        &BTreeSet::from(["9999910100".to_owned()]),
    );
    assert!(split
        .iter()
        .all(|row| row[1].as_deref() != Some("9999910100")));
    let both = vec![(
        "209906".to_owned(),
        units(&[("a", "9999920100"), ("b", "9999910100")]),
    )];
    let (_, served) = admin_release(&both, &remap, &BTreeSet::new());
    let holders: Vec<_> = served
        .iter()
        .filter(|row| row[1].as_deref() == Some("9999910100"))
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(holders, vec![Some("b".to_owned())]);
}

#[test]
fn the_admin_rows_join_the_built_tables_under_the_national_scope() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    create_built(&connection)?;
    let snapshots = vec![("209906".to_owned(), units(&[("a", "9999920100")]))];
    let (registry, bridge) = admin_release(&snapshots, &BTreeMap::new(), &BTreeSet::new());
    insert_admin(&connection, &registry, &bridge)?;
    assert_eq!(built_counts(&connection)?, (1, 1));
    let scope: String = connection.query_row(
        "SELECT DISTINCT unit || '/' || scope FROM built_registry",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(scope, "admin/national");
    Ok(())
}

/// The crosswalk is the current table's answer, not a walk of the change table's pairs: on a day
/// before the changes take effect the table resolves no superseded code, so nothing is carried
/// (SSOT item 1).
#[test]
fn the_crosswalk_reads_the_resolution_the_current_table_holds() -> anyhow::Result<()> {
    let connection = connection(ROWS, PAIRS)?;
    compute_code_current(&connection, "20990630")?;
    load_remap(&connection, &Source::Local)?;
    let (remap, ambiguous) = remap_of(&connection)?;
    assert!(remap.is_empty() && ambiguous.is_empty());
    compute_code_current(&connection, "20990701")?;
    load_remap(&connection, &Source::Local)?;
    assert!(remap_of(&connection)?.0.contains_key("9999910200"));
    Ok(())
}

const BEFORE: &str = "synthetic__parcel-209903";

/// The registry of a lot that stands (`near`, `far`) and of ones that ended when `SERVED` came, and both editions' lots.
fn ended_lots() -> anyhow::Result<(Connection, tempfile::TempDir)> {
    let (split, gap, nothing, given_again) = (
        "9999910100100010000",
        "9999910100100020000",
        "9999910100100030000",
        "9999910100100040000",
    );
    let (near, far) = ("9999910100100050000", "9999910100100060000");
    let grazing = "9999910100100070000";
    let stood = |id, pnu| {
        (
            id,
            pnu,
            "current",
            Some("2099-03-01"),
            None,
            None,
            T1,
            BEFORE,
        )
    };
    let ended = |id, pnu| {
        (
            id,
            pnu,
            "historic",
            None,
            Some("2099-06-01"),
            None,
            T2,
            SERVED,
        )
    };
    let opened = |id, pnu| {
        (
            id,
            pnu,
            "current",
            Some("2099-06-01"),
            None,
            None,
            T2,
            SERVED,
        )
    };
    let connection = connection(
        &[
            stood("split", split),
            ended("split", split),
            stood("gap", gap),
            ended("gap", gap),
            stood("nothing", nothing),
            ended("nothing", nothing),
            stood("given_again", given_again),
            ended("given_again", given_again),
            opened("another", given_again),
            opened("near", near),
            opened("far", far),
            opened("grazing", grazing),
        ],
        &[],
    )?;
    connection.execute_batch(
        "INSTALL spatial; LOAD spatial; CREATE TABLE silver_parcel_boundary (pnu VARCHAR, \
        source_snapshot_id VARCHAR, geometry_wkb BLOB, valid_to_utc TIMESTAMP);",
    )?;
    for (edition, pnu, west, east) in [
        (BEFORE, split, 0.0, 10.0),
        (BEFORE, gap, 20.0, 30.0),
        (BEFORE, nothing, 40.0, 50.0),
        (BEFORE, given_again, 0.0, 3.0),
        // The point of 0 to 10 is at 5, in `near`; that of 20 to 30 is at 25, where no lot is drawn.
        (SERVED, near, 0.0, 6.0),
        (SERVED, far, 6.0, 22.0),
        (SERVED, given_again, 28.0, 29.0),
        // Over a two-hundredth of `nothing`.
        (SERVED, grazing, 49.95, 60.0),
    ] {
        connection.execute_batch(&format!(
            "INSERT INTO silver_parcel_boundary VALUES ('{pnu}', '{edition}', \
               ST_AsWKB(ST_MakeEnvelope({west}, 0, {east}, 10))::BLOB, NULL);"
        ))?;
    }
    let dir = tempfile::tempdir()?;
    load_parcel_rows(
        &connection,
        &Source::Local,
        &[BEFORE.to_owned(), SERVED.to_owned()],
        dir.path(),
    )?;
    Ok((connection, dir))
}

/// Each ended place, the longitude of its point and the place standing there.
type Spots = BTreeMap<String, (Option<f64>, Option<String>)>;

fn spots(connection: &Connection) -> anyhow::Result<Spots> {
    Ok(connection
        .prepare("SELECT place_id, round(last_lon, 1), now_at FROM ended_places")?
        .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn a_parcel_that_ended_names_the_one_standing_on_its_spot() -> anyhow::Result<()> {
    let (connection, _dir) = ended_lots()?;
    let found = locate_ended(&connection, &Source::Local, SERVED)?;
    assert_eq!(
        found,
        Located {
            places: 4,
            unplaced: 0,
            unanswered: 1
        }
    );
    let at = |lon: f64, id: Option<&str>| (Some(lon), id.map(str::to_owned));
    assert_eq!(
        spots(&connection)?,
        BTreeMap::from([
            ("split".to_owned(), at(5.0, Some("near"))),
            // No lot holds its point: the one over most of it.
            ("gap".to_owned(), at(25.0, Some("far"))),
            ("nothing".to_owned(), at(45.0, None)),
            // Its own last shape, not that of the lot its number was given to.
            ("given_again".to_owned(), at(1.5, Some("near"))),
        ])
    );
    load_remap_of_no_change(&connection)?;
    create_built(&connection)?;
    load_former_numbers(&connection, &Source::Local)?;
    build_parcel_scope(&connection, "99")?;
    let built: Vec<(String, Option<String>)> = connection
        .prepare("SELECT place_id, now_at FROM built_registry WHERE last_lon IS NOT NULL ORDER BY place_id")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        built.len(),
        4,
        "only the ended places have a last point: {built:?}"
    );
    assert_eq!(built[3], ("split".to_owned(), Some("near".to_owned())));
    Ok(())
}

fn load_remap_of_no_change(connection: &Connection) -> anyhow::Result<()> {
    compute_code_current(
        connection,
        crate::legal_dong_code_change_stage::EVERY_RECORDED_DAY,
    )?;
    load_remap(connection, &Source::Local)
}

/// What the last release found holds in a build of its own edition and code, but for a place that stands no more; a build of
/// another keeps the points alone.
#[test]
fn a_spot_found_before_is_not_looked_for_again() -> anyhow::Result<()> {
    let (connection, _dir) = ended_lots()?;
    connection.execute_batch(&format!(
        "CREATE TABLE last_release AS SELECT 'parcel' AS unit, '99' AS scope, place_id, 'historic' AS status, \
           25.0::DOUBLE AS last_lon, 5.0::DOUBLE AS last_lat, now_at, 1::BIGINT AS {}, NULL::VARCHAR AS {} \
         FROM (VALUES ('split', 'far'), ('given_again', 'gone')) v(place_id, now_at);",
        lakehouse_domain::GOLD_VERSION_SEQ_COLUMN,
        lakehouse_domain::GOLD_VERSIONS_REMOVAL_COLUMN,
    ))?;
    let versions = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name)
        .context("the registry has a contract")?;
    load_located(&connection, versions, "last_release", true)?;
    let kept = spots(&connection)?;
    assert_eq!(kept["split"], (Some(25.0), Some("far".to_owned())));
    assert_eq!(kept["given_again"], (Some(25.0), None));
    assert_eq!(kept["gap"], (None, None));
    load_located(&connection, versions, "last_release", false)?;
    assert_eq!(spots(&connection)?["split"], (Some(25.0), None));
    Ok(())
}
