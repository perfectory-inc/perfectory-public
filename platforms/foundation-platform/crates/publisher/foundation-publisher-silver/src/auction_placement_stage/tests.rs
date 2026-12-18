//! Where an auction's rows are served, on synthetic parcels (PNUs under `99999`): under its own
//! served PNU, a successor over an official 1:1 link, an earlier form of its code the served edition
//! still has, or flagged `lineage_missing` (a split or merge carries nothing, root ADR-0645 §5) —
//! the cases of `onbid.placed` and `served_form_candidates`.

use duckdb::Connection;

use super::*;
use crate::legal_dong_code_change_stage::fixture_code_current;

const OWN: &str = "9999910100100010000";
const SUCCESSOR: &str = "9999910100100020000";
const MERGED_INTO: &str = "9999910100100030000";
const RENUMBERED: &str = "9999910100100050000";
const MERGED_SOURCE: &str = "9999910100100060000";
const SPLIT_SOURCE: &str = "9999910100100070000";
const SPLIT_CHILD: &str = "9999910100100090000";
const NO_PATH: &str = "9999910100100080000";
/// The served edition predates the pair 10200 → 10300: it still holds the lot under the old code.
const OLD_FORM: &str = "9999910200100040000";
const NEW_FORM: &str = "9999910300100040000";

fn setup(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
           effective_date VARCHAR, source VARCHAR); \
         INSERT INTO code_changes VALUES \
           ('pair', '9999910200', '9999910300', 'eupmyeondong', '2099-01-01', 'official:x'); \
         CREATE TABLE served (pnu VARCHAR); \
         INSERT INTO served VALUES ('{OWN}'), ('{SUCCESSOR}'), ('{MERGED_INTO}'), ('{SPLIT_CHILD}'), ('{OLD_FORM}'); \
         CREATE TABLE rounds (round_key VARCHAR, pnu VARCHAR, ltno_pnu_raw VARCHAR); \
         INSERT INTO rounds VALUES \
           ('own', '{OWN}', NULL), \
           ('raw', NULL, '{OWN}'), \
           ('renumbered', '{RENUMBERED}', NULL), \
           ('split', '{SPLIT_SOURCE}', NULL), \
           ('merged', '{MERGED_SOURCE}', NULL), \
           ('nowhere', '{NO_PATH}', NULL), \
           ('old-code', NULL, '{OLD_FORM}'), \
           ('unplaced', NULL, '외 6필지'); \
         CREATE TABLE lineage (predecessor_pnu VARCHAR, successor_pnu VARCHAR, relation VARCHAR, \
           grade VARCHAR, evidence_kind VARCHAR, evidence_ref VARCHAR); \
         INSERT INTO lineage VALUES \
           ('{RENUMBERED}', '{SUCCESSOR}', 'code_change', 'official', 'official_record', 'official:a'), \
           ('{SPLIT_SOURCE}', '{SPLIT_CHILD}', 'split', 'official', 'official_record', 'official:b'), \
           ('{MERGED_SOURCE}', '{MERGED_INTO}', 'merge', 'official', 'official_record', 'official:c');"
    ))?;
    Ok(())
}

fn placed(connection: &Connection) -> anyhow::Result<Vec<(String, String, Option<String>)>> {
    Ok(connection
        .prepare("SELECT round_key, pnu, attached_via FROM placed ORDER BY round_key, pnu")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?)
}

fn run(connection: &Connection) -> anyhow::Result<Placed> {
    fixture_code_current(connection, "code_changes", "code_current_read")?;
    crosswalk(connection, "code_current_read")?;
    locate(connection, "rounds", "pnu", "ltno_pnu_raw")?;
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE carry_sources AS SELECT DISTINCT source_pnu AS pnu FROM located \
         WHERE source_pnu IS NOT NULL AND source_pnu NOT IN (SELECT pnu FROM served);",
    )?;
    crate::lineage_carry_stage::carry_tables(connection)?;
    place(connection, "served")
}

#[test]
fn every_row_is_served_where_onbid_places_it() -> anyhow::Result<()> {
    let connection = crate::duckdb_parquet_stage::open_engine(None, None)?;
    setup(&connection)?;
    let counts = run(&connection)?;
    let row = |key: &str, pnu: &str, via: Option<&str>| {
        (key.to_owned(), pnu.to_owned(), via.map(str::to_owned))
    };
    assert_eq!(
        placed(&connection)?,
        [
            // A merge carries nothing: the row stays on its retired parcel.
            row("merged", MERGED_SOURCE, Some(LINEAGE_MISSING)),
            row("nowhere", NO_PATH, Some(LINEAGE_MISSING)),
            // The source's code is carried to the current one, and the served edition still has the
            // lot under the old form.
            row("old-code", OLD_FORM, Some(SERVED_EDITION_GRADE)),
            row("own", OWN, None),
            // The source's own PNU text when the load resolved none.
            row("raw", OWN, None),
            row("renumbered", SUCCESSOR, Some("lineage:official")),
            // Nor does a split.
            row("split", SPLIT_SOURCE, Some(LINEAGE_MISSING)),
        ]
    );
    assert_eq!(
        counts,
        Placed {
            located: 7,
            own: 2,
            carried: 2,
            stranded: 3
        }
    );
    // A stranded row is placed, counted and never served.
    let servable: i64 = connection.query_row(
        &format!("SELECT count(*) FROM ({SERVABLE_SQL})"),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(servable, 4);
    Ok(())
}

#[test]
fn a_located_pnu_is_carried_to_the_current_code_and_prose_is_never_a_pnu() -> anyhow::Result<()> {
    let connection = crate::duckdb_parquet_stage::open_engine(None, None)?;
    setup(&connection)?;
    fixture_code_current(&connection, "code_changes", "code_current_read")?;
    crosswalk(&connection, "code_current_read")?;
    locate(&connection, "rounds", "pnu", "ltno_pnu_raw")?;
    let located: Vec<(String, Option<String>)> = connection
        .prepare("SELECT round_key, source_pnu FROM located WHERE round_key IN ('old-code', 'unplaced') ORDER BY 1")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        located,
        [
            ("old-code".to_owned(), Some(NEW_FORM.to_owned())),
            ("unplaced".to_owned(), None)
        ]
    );
    assert!(locate(&connection, "rounds; DROP TABLE x", "pnu", "ltno_pnu_raw").is_err());
    Ok(())
}
