//! The registry step gives the answers the Spark job's Python gave.
//!
//! `fixtures/python_answers.json` is what `parcel_identity` (the id, the fold, advance, upgrade),
//! `parcel_registry_frames.advance_groups` and `lineage_review_queue` (a steward's fingerprint and
//! resolution) made of the cases `test_parcel_registry_frames.py` and `test_lineage_review_queue.py`
//! held, written before the job was removed. Reserved 99999 codes and 2099 dates only. Under
//! `parcel-identity.v2` (2026-12-09) its `jurisdiction_transfer` links read `parcel_number_change`,
//! an identity relation of the new rules as the other was of the old, and its run ids are the same
//! recipe over the new rules' name.

use std::collections::BTreeSet;

use anyhow::Context as _;
use serde_json::Value;

use super::{
    advance_groups, caught_up, count, editions_through, fingerprint, read_rules_version,
    resolve_stewarded, run_id, run_step, served, step, steward_resolved, text_rows, LineageRow,
    Mode, StepRequest, EARLIER_ID_RULES_VERSION, ID_RULES_VERSION, PROBLEMS, READ_ID_RULES_VERSION,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

type RegistryRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn answers() -> anyhow::Result<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/parcel_registry_stage/fixtures/python_answers.json");
    Ok(serde_json::from_str(&std::fs::read_to_string(&path)?)?)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn list<'a>(value: &'a Value, what: &str) -> anyhow::Result<&'a Vec<Value>> {
    value
        .as_array()
        .with_context(|| format!("{what} is a list"))
}

fn registry_rows(value: &Value) -> anyhow::Result<BTreeSet<RegistryRow>> {
    list(value, "registry rows")?
        .iter()
        .map(|row| {
            Ok((
                text(&row[0]).context("parcel id")?,
                text(&row[1]).context("pnu")?,
                text(&row[2]).context("status")?,
                text(&row[3]),
                text(&row[4]),
                text(&row[5]),
            ))
        })
        .collect()
}

/// A stage with the registry's readers and the three input tables, empty.
fn stage() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(step("macros")?)?;
    stage.connection().execute_batch(
        "CREATE TEMP TABLE registry_region (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR, \
         valid_to VARCHAR, redirect_to VARCHAR, to_snapshot_id VARCHAR);
         CREATE TEMP TABLE registry_earlier (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR, \
         valid_to VARCHAR, redirect_to VARCHAR);
         CREATE TEMP TABLE registry_after (pnu VARCHAR);
         CREATE TEMP TABLE registry_on_ledger (pnu VARCHAR);
         CREATE TEMP TABLE lineage_pair (predecessor_pnu VARCHAR, successor_pnu VARCHAR, relation VARCHAR, grade VARCHAR, \
         evidence_kind VARCHAR, evidence_ref VARCHAR, derived_at_utc TIMESTAMPTZ, from_snapshot_id VARCHAR, \
         to_snapshot_id VARCHAR);",
    )?;
    Ok((directory, stage))
}

fn put_registry(stage: &DuckDbParquetStage, rows: &BTreeSet<RegistryRow>) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_region")?;
    for (parcel_id, pnu, status, valid_from, valid_to, redirect_to) in rows {
        appender.append_row(duckdb::params![
            parcel_id,
            pnu,
            status,
            valid_from,
            valid_to,
            redirect_to,
            "synthetic__parcel-209906"
        ])?;
    }
    appender.flush()?;
    Ok(())
}

fn put_after(stage: &DuckDbParquetStage, pnus: &Value) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_after")?;
    for pnu in list(pnus, "the edition's parcels")? {
        appender.append_row(duckdb::params![text(pnu)])?;
    }
    appender.flush()?;
    Ok(())
}

/// Links as (predecessor, successor, relation, grade, evidence kind), of one derivation.
fn put_links(stage: &DuckDbParquetStage, links: &Value) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("lineage_pair")?;
    for link in list(links, "links")? {
        appender.append_row(duckdb::params![
            text(&link[0]),
            text(&link[1]),
            text(&link[2]),
            text(&link[3]),
            text(&link[4]),
            Option::<String>::None,
            Option::<String>::None,
            "synthetic__parcel-209906",
            "synthetic__parcel-209909"
        ])?;
    }
    appender.flush()?;
    Ok(())
}

fn staged_rows(stage: &DuckDbParquetStage, table: &str) -> anyhow::Result<BTreeSet<RegistryRow>> {
    let rows = stage
        .connection()
        .prepare(&format!(
            "SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to FROM {table}"
        ))?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(rows)
}

fn pairs(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<Vec<String>>> {
    let rows = stage
        .connection()
        .prepare(query)?
        .query_map([], |row| Ok(vec![row.get::<_, String>(0)?, row.get(1)?]))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn expected_pairs(value: &Value) -> anyhow::Result<Vec<Vec<String>>> {
    list(value, "pairs")?
        .iter()
        .map(|pair| {
            Ok(vec![
                text(&pair[0]).context("pnu")?,
                text(&pair[1]).context("id")?,
            ])
        })
        .collect()
}

/// The lineage as the registry reads it, from `lineage_pair`.
fn carry(stage: &DuckDbParquetStage, day: &str) -> anyhow::Result<()> {
    run_step(stage, "lineage", day)?;
    resolve_stewarded(stage)?;
    run_step(stage, "carry", day)
}

#[test]
fn a_parcel_id_is_the_uuid5_python_makes() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    for case in list(&answers()?["ids"], "ids")? {
        let id: String = stage.connection().query_row(
            "SELECT parcel_id_for(?, ?)",
            duckdb::params![text(&case[0]), text(&case[1])],
            |row| row.get(0),
        )?;
        assert_eq!(Some(id), text(&case[2]));
    }
    Ok(())
}

#[test]
fn an_advance_appends_the_rows_parcel_identity_appends() -> anyhow::Result<()> {
    let answers = answers()?;
    // Python closed every vanished PNU. The two no lineage link names close because the land and
    // forest ledger no longer holds them (the ledger is empty).
    let expected_rows = registry_rows(&answers["advance"]["rows"])?;
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry_rows(&answers["registry"])?)?;
    put_after(&stage, &answers["after"])?;
    put_links(&stage, &answers["links"])?;
    carry(&stage, "2099-09-01")?;
    run_step(&stage, "current", "2099-09-01")?;
    run_step(&stage, "advance", "2099-09-01")?;
    assert_eq!(staged_rows(&stage, "registry_rows")?, expected_rows);
    let counts: Vec<i64> = stage.connection().query_row(
        "SELECT kept, carried, issued, retired, missing, redirected FROM registry_counts",
        [],
        |row| {
            Ok(vec![
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ])
        },
    )?;
    // Python's (kept, carried, issued, retired, redirected) was (1, 3, 4, 4, 0).
    assert_eq!(
        list(&answers["advance"]["counts"], "counts")?
            .iter()
            .map(|count| count.as_i64().unwrap_or(-1))
            .collect::<Vec<_>>(),
        vec![1, 3, 4, 4, 0]
    );
    assert_eq!(counts, vec![1, 3, 4, 4, 0, 0]);
    // The row a carry opens names the method of the link that carried the id; no other row names
    // one (the bridge reads it).
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, method FROM registry_rows WHERE method IS NOT NULL ORDER BY pnu"
        )?,
        [
            "9999920100100010000",
            "9999920100100020000",
            "9999920100100030000"
        ]
        .map(|pnu| vec![pnu.to_owned(), "t".to_owned()])
    );
    run_step(&stage, "check", "2099-09-01")?;
    // The step reads its problems with this query, so it must parse (a bare `at` did not, DuckDB 2.0).
    assert_eq!(text_rows(&stage, PROBLEMS)?, Vec::new());
    Ok(())
}

/// The edition-gap incident: 202610 lacked 92,336 parcels of 48 that 202609 and 202611 hold. A
/// PNU an edition lacks with no lineage link at `evidence_weak` or stronger (none, or only one a
/// steward has yet to decide) keeps its id, and the edition that holds it again keeps the same id.
#[test]
fn a_parcel_an_edition_lacks_without_evidence_keeps_its_id_and_returns_with_it(
) -> anyhow::Result<()> {
    let registry: BTreeSet<RegistryRow> = [
        "9999910100100010000",
        "9999910100100020000",
        "9999910100100030000",
    ]
    .iter()
    .map(|pnu| {
        (
            format!("id-{pnu}"),
            (*pnu).to_owned(),
            "current".to_owned(),
            Some("2099-06-01".to_owned()),
            None,
            None,
        )
    })
    .collect();
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry)?;
    put_after(&stage, &serde_json::json!(["9999910100100010000"]))?;
    put_on_ledger(&stage, &["9999910100100020000", "9999910100100030000"])?;
    put_links(
        &stage,
        &serde_json::json!([[
            "9999910100100030000",
            "9999910100100040000",
            "code_change",
            "needs_review",
            "same_lot_unrecorded_dong"
        ]]),
    )?;
    carry(&stage, "2099-09-01")?;
    run_step(&stage, "current", "2099-09-01")?;
    run_step(&stage, "advance", "2099-09-01")?;
    let gap_rows = staged_rows(&stage, "registry_rows")?;
    assert!(
        gap_rows
            .iter()
            .all(|row| row.1 != "9999910100100020000" && row.1 != "9999910100100030000"),
        "{gap_rows:?}"
    );
    let (retired, missing): (i64, i64) = stage.connection().query_row(
        "SELECT retired, missing FROM registry_counts",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((retired, missing), (0, 2));

    let (_returned, stage) = self::stage()?;
    let mut held = registry;
    held.extend(gap_rows);
    put_registry(&stage, &held)?;
    put_after(
        &stage,
        &serde_json::json!(["9999910100100010000", "9999910100100020000"]),
    )?;
    carry(&stage, "2099-10-01")?;
    run_step(&stage, "current", "2099-10-01")?;
    run_step(&stage, "advance", "2099-10-01")?;
    assert!(staged_rows(&stage, "registry_rows")?
        .iter()
        .all(|row| row.1 != "9999910100100020000"));
    run_step(&stage, "check", "2099-10-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, parcel_id FROM registry_final WHERE pnu = '9999910100100020000'"
        )?,
        vec![vec![
            "9999910100100020000".to_owned(),
            "id-9999910100100020000".to_owned()
        ]]
    );
    Ok(())
}

/// Parcels the land and forest ledger dated on or after the edition still holds.
fn put_on_ledger(stage: &DuckDbParquetStage, pnus: &[&str]) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_on_ledger")?;
    for pnu in pnus {
        appender.append_row(duckdb::params![pnu])?;
    }
    appender.flush()?;
    Ok(())
}

/// The three ends of a parcel an edition lacks: a lineage link
/// at `evidence_weak` or stronger closes it, the land and forest ledger's not holding it closes it,
/// and one the ledger holds that no such link names is missing and keeps its id.
#[test]
fn a_vanished_parcel_closes_on_a_link_or_the_ledger_and_is_missing_otherwise() -> anyhow::Result<()>
{
    let (linked, closed, held) = (
        "9999910100100020000",
        "9999910100100030000",
        "9999910100100040000",
    );
    let registry: BTreeSet<RegistryRow> = ["9999910100100010000", linked, closed, held]
        .iter()
        .map(|pnu| {
            (
                format!("id-{pnu}"),
                (*pnu).to_owned(),
                "current".to_owned(),
                Some("2099-06-01".to_owned()),
                None,
                None,
            )
        })
        .collect();
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry)?;
    put_after(
        &stage,
        &serde_json::json!(["9999910100100010000", "9999910100100050000"]),
    )?;
    // The linked parcel merged into the kept one; the ledger still holds it and the held one.
    put_links(
        &stage,
        &serde_json::json!([[
            linked,
            "9999910100100010000",
            "merge",
            "official",
            "history_text"
        ]]),
    )?;
    put_on_ledger(&stage, &[linked, held])?;
    carry(&stage, "2099-09-01")?;
    run_step(&stage, "current", "2099-09-01")?;
    run_step(&stage, "advance", "2099-09-01")?;
    let closing = pairs(
        &stage,
        "SELECT pnu, status FROM registry_rows WHERE status = 'historic' ORDER BY pnu",
    )?;
    assert_eq!(
        closing,
        vec![
            vec![linked.to_owned(), "historic".to_owned()],
            vec![closed.to_owned(), "historic".to_owned()],
        ]
    );
    assert_eq!(
        pairs(&stage, "SELECT pnu, parcel_id FROM registry_missing")?,
        vec![vec![held.to_owned(), format!("id-{held}")]]
    );
    let (retired, missing): (i64, i64) = stage.connection().query_row(
        "SELECT retired, missing FROM registry_counts",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((retired, missing), (2, 1));
    run_step(&stage, "check", "2099-09-01")?;
    Ok(())
}

/// Lineage rows as the steward cases write them: (predecessor, successor, relation, grade, evidence
/// kind, evidence ref, from snapshot, to snapshot).
fn put_lineage(stage: &DuckDbParquetStage, rows: &Value) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("lineage_pair")?;
    for row in lineage(rows)? {
        appender.append_row(duckdb::params![
            row.predecessor_pnu,
            row.successor_pnu,
            row.relation,
            row.grade,
            row.evidence_kind,
            row.evidence_ref,
            Option::<String>::None,
            row.from_snapshot_id,
            row.to_snapshot_id
        ])?;
    }
    appender.flush()?;
    Ok(())
}

/// A registered edition where 9999910100100030000 is missing (current, the edition lacks it) and
/// its candidate 9999920100100030000 took a fresh id, upgraded over `links`.
fn upgrade_from_a_missing_parcel(
    links: &Value,
) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let (old, new) = ("9999910100100030000", "9999920100100030000");
    let registry: BTreeSet<RegistryRow> =
        [("id-old", old, "2099-06-01"), ("id-new", new, "2099-09-01")]
            .into_iter()
            .map(|(id, pnu, day)| {
                (
                    id.to_owned(),
                    pnu.to_owned(),
                    "current".to_owned(),
                    Some(day.to_owned()),
                    None,
                    None,
                )
            })
            .collect();
    let (directory, stage) = stage()?;
    put_registry(&stage, &registry)?;
    put_after(&stage, &serde_json::json!([new]))?;
    put_lineage(&stage, links)?;
    carry(&stage, "2099-10-01")?;
    run_step(&stage, "current", "2099-10-01")?;
    run_step(&stage, "closed", "2099-10-01")?;
    run_step(&stage, "upgrade", "2099-10-01")?;
    Ok((directory, stage))
}

/// W121g's review of the edition-gap rule: a lot of a 동 code no pair carries is quarantined with a
/// `needs_review` link, so the advance leaves it missing and its candidate gets a fresh id. When a
/// steward decides the link, the upgrade joins the two ids: the candidate takes the missing
/// parcel's id back and the missing PNU closes, so no two ids stay current for one parcel.
#[test]
fn a_steward_decision_from_a_missing_parcel_joins_the_two_ids() -> anyhow::Result<()> {
    let (old, new) = ("9999910100100030000", "9999920100100030000");
    let answers = answers()?;
    let case = &list(&answers["steward"], "steward cases")?[0];
    let (_directory, stage) = upgrade_from_a_missing_parcel(&case["rows"])?;
    let day = Some("2099-10-01".to_owned());
    assert_eq!(
        staged_rows(&stage, "registry_rows")?,
        [
            (
                "id-new".to_owned(),
                new.to_owned(),
                "redirected".to_owned(),
                day.clone(),
                None,
                Some("id-old".to_owned()),
            ),
            (
                "id-old".to_owned(),
                new.to_owned(),
                "current".to_owned(),
                day.clone(),
                None,
                None,
            ),
            (
                "id-old".to_owned(),
                old.to_owned(),
                "historic".to_owned(),
                None,
                day,
                None,
            ),
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    run_step(&stage, "check", "2099-10-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, parcel_id FROM registry_final ORDER BY 1"
        )?,
        vec![vec![new.to_owned(), "id-old".to_owned()]]
    );
    Ok(())
}

/// Coordinator D2: a registered edition's ids are published. A derivation that finds stronger
/// evidence after (lineage rules v3, a late official record) adds lineage but moves no id; only a
/// steward's decision does.
#[test]
fn stronger_derived_evidence_on_a_registered_edition_moves_no_published_id() -> anyhow::Result<()> {
    let (_directory, stage) = upgrade_from_a_missing_parcel(&serde_json::json!([[
        "9999910100100030000",
        "9999920100100030000",
        "code_change",
        "official",
        "history_text",
        null,
        "s1",
        "s2"
    ]]))?;
    assert!(staged_rows(&stage, "registry_rows")?.is_empty());
    Ok(())
}

/// Python's upgrade redirected the interim id over the stronger derived links; since coordinator D2
/// only a steward's decision moves a registered edition's id.
#[test]
fn the_fold_is_parcel_identitys_and_stronger_derived_links_redirect_nothing() -> anyhow::Result<()>
{
    let answers = answers()?;
    let (_directory, stage) = stage()?;
    let mut advanced = registry_rows(&answers["registry"])?;
    advanced.extend(registry_rows(&answers["advance"]["rows"])?);
    put_registry(&stage, &advanced)?;
    put_links(&stage, &answers["stronger_links"])?;
    carry(&stage, "2099-10-01")?;
    run_step(&stage, "current", "2099-10-01")?;
    run_step(&stage, "closed", "2099-10-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, parcel_id FROM registry_current ORDER BY 1, 2"
        )?,
        expected_pairs(&answers["advanced_fold"]["current"])?
    );
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, parcel_id FROM registry_closed ORDER BY 1, 2"
        )?,
        expected_pairs(&answers["advanced_fold"]["closed"])?
    );
    run_step(&stage, "upgrade", "2099-10-01")?;
    assert_eq!(answers["upgrade"]["redirected"].as_i64(), Some(1));
    assert!(staged_rows(&stage, "registry_rows")?.is_empty());
    let redirected: i64 =
        stage
            .connection()
            .query_row("SELECT redirected FROM registry_counts", [], |row| {
                row.get(0)
            })?;
    assert_eq!(redirected, 0);
    Ok(())
}

#[test]
fn two_identity_claims_on_one_successor_are_a_conflict() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'parcel_number_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100010000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let conflicts: Vec<String> = stage
        .connection()
        .prepare("SELECT successor_pnu FROM lineage_conflicts")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(conflicts, ["9999920100100010000"]);
    Ok(())
}

/// The official predecessors the registry has no row of are counted; a registered one, and one
/// only a weaker link names, are not (the size of the history the registry lacks).
#[test]
fn the_official_predecessors_the_registry_lacks_are_counted() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO registry_region VALUES
           ('p1', '9999910100100010000', 'current', '2099-06-01', NULL, NULL, 'a');
         INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100020000', 'parcel_number_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100030000', '9999920100100030000', 'split', 'inferred', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let unregistered: Vec<String> = stage
        .connection()
        .prepare("SELECT predecessor_pnu FROM lineage_unregistered")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(unregistered, ["9999910100100020000"]);
    Ok(())
}

/// A grade ranks by its place in `lineage_carry::GRADES` (SSOT 28): `inferred` outranks
/// `code_derived`, so the inferred split is the successor's best link and nothing carries. Ranked
/// as one, the tie went to the code change by relation and it carried.
#[test]
fn an_inferred_link_outranks_a_code_derived_one() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'code_change', 'code_derived', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100010000', 'split', 'inferred', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let carried: i64 =
        stage
            .connection()
            .query_row("SELECT count(*) FROM registry_carry", [], |row| row.get(0))?;
    assert_eq!(carried, 0);
    Ok(())
}

#[test]
fn a_parcel_without_an_id_is_refused() -> anyhow::Result<()> {
    let answers = answers()?;
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry_rows(&answers["registry"])?)?;
    stage.connection().execute_batch(
        "INSERT INTO registry_after VALUES ('9999920100100090000');
         CREATE TEMP TABLE registry_rows AS SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to \
         FROM registry_region WHERE false;",
    )?;
    run_step(&stage, "check", "2099-09-01")?;
    let problems: Vec<String> = stage
        .connection()
        .prepare("SELECT problem FROM registry_problems")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(problems, ["no current id: 9999920100100090000"]);
    Ok(())
}

/// The table appends every derivation run: a pair derived again after a supersession holds two
/// runs, and only the newest one's rows are read; of one predecessor's code-change links, only
/// those of the best-graded pair source stand.
#[test]
fn only_the_newest_derivation_and_the_best_pair_source_are_read() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           -- the first run linked 1 -> A; the second run withdrew it and linked 1 -> B
           ('9999910100100010000', '9999920100100010000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:children', to_timestamp(4070000000), 'a', 'b'),
           ('9999910100100090000', '9999920100100010000', 'parcel_number_change', 'pending', 'x', NULL, to_timestamp(4070000900), 'a', 'b'),
           ('9999910100100010000', '9999920100100020000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:children', to_timestamp(4070000900), 'a', 'b'),
           -- two pair sources for one predecessor: the official one stands
           ('9999910100100030000', '9999920100100030000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:parcel-jibun:x', to_timestamp(4070000900), 'a', 'b'),
           ('9999910100100030000', '9999920100100040000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'official:y', to_timestamp(4070000900), 'a', 'b')",
    )?;
    run_step(&stage, "lineage", "2099-09-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT predecessor_pnu, successor_pnu FROM lineage_resolved ORDER BY 1, 2"
        )?,
        [
            ["9999910100100010000", "9999920100100020000"],
            ["9999910100100030000", "9999920100100040000"],
            ["9999910100100090000", "9999920100100010000"],
        ]
    );
    Ok(())
}

#[test]
fn a_link_across_sido_reads_them_as_one_region() -> anyhow::Result<()> {
    let answers = answers()?;
    let groups = &answers["groups"];
    let strings = |value: &Value| -> anyhow::Result<Vec<String>> {
        list(value, "strings")?
            .iter()
            .map(|item| text(item).context("a string"))
            .collect()
    };
    let links = list(&groups["links"], "links")?
        .iter()
        .map(|link| Ok((text(&link[0]).context("a")?, text(&link[1]).context("b")?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let found = advance_groups(&links, &strings(&groups["to"])?, &strings(&groups["from"])?);
    let expected = list(&groups["expected"], "groups")?
        .iter()
        .map(|group| {
            Ok((
                text(&group[0]).context("to")?,
                text(&group[1]).context("from")?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(found, expected);
    assert_eq!(
        advance_groups(&[], &["98".to_owned()], &["98".to_owned()]),
        [("98".to_owned(), "98".to_owned())]
    );
    Ok(())
}

#[test]
fn a_read_as_of_an_edition_holds_it_and_the_ones_before() {
    let editions = ["209906", "209909", "209910"].map(|name| format!("synthetic__parcel-{name}"));
    assert_eq!(
        editions_through(&editions, "synthetic__parcel-209909"),
        editions[..2]
    );
}

/// 시도 98 holds four parcels and 99 a hundred in the first edition. Each case is a later edition's
/// parcels and the registry rows of its advance, as (status, id, PNU, valid from, valid to).
struct Later<'a> {
    parcels: Vec<String>,
    rows: Vec<(&'a str, String, String, &'a str, &'a str)>,
}

fn lot(sido: u8, number: u32) -> String {
    format!("{sido}99910100{number:09}")
}

fn first_edition() -> Vec<String> {
    (0..4)
        .map(|n| lot(98, n))
        .chain((0..100).map(|n| lot(99, n)))
        .collect()
}

/// What is served when `later` follow the first edition, one name each, each registered.
fn served_after(later: &[(&str, Later<'_>)], from: Option<&str>) -> anyhow::Result<super::Served> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TABLE parcels (pnu VARCHAR, source_snapshot_id VARCHAR);
         CREATE TABLE registry (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR,
           valid_to VARCHAR, redirect_to VARCHAR, to_snapshot_id VARCHAR);",
    )?;
    let parcel = "INSERT INTO parcels VALUES (?, ?)";
    let row = "INSERT INTO registry VALUES (?, ?, ?, nullif(?, ''), nullif(?, ''), NULL, ?)";
    for pnu in first_edition() {
        connection.execute(parcel, duckdb::params![pnu, "p-209906"])?;
        let id = format!("id-{pnu}");
        connection.execute(
            row,
            duckdb::params![id, pnu, "current", "2099-06-01", "", "p-209906"],
        )?;
    }
    for (edition, held) in later {
        for pnu in &held.parcels {
            connection.execute(parcel, duckdb::params![pnu, edition])?;
        }
        for (status, id, pnu, from, to) in &held.rows {
            connection.execute(row, duckdb::params![id, pnu, status, from, to, edition])?;
        }
    }
    served(connection, "registry", "parcels", from, 0.01)
}

/// The rows that register an edition in both 시도 without moving a place.
fn registered<'a>(day: &'a str) -> Vec<(&'a str, String, String, &'a str, &'a str)> {
    [lot(98, 900), lot(99, 900)]
        .into_iter()
        .map(|pnu| ("current", format!("id-{pnu}"), pnu, day, ""))
        .collect()
}

#[test]
fn the_newest_edition_registered_whole_is_served() -> anyhow::Result<()> {
    let whole = Later {
        parcels: first_edition(),
        rows: registered("2099-09-01"),
    };
    let half = Later {
        parcels: first_edition(),
        rows: registered("2099-10-01").split_off(1),
    };
    let found = served_after(&[("p-209909", whole), ("p-209910", half)], None)?;
    assert_eq!(found.edition, "p-209909");
    assert_eq!(
        found.passed_over,
        [(
            "p-209910".to_owned(),
            "the registry lacks it in 시도 98".to_owned()
        )]
    );
    Ok(())
}

#[test]
fn an_edition_that_lost_a_regions_places_is_passed_over_until_one_holds_them() -> anyhow::Result<()>
{
    // Two of the hundred lots of 99 are gone and no row closes them: 2% there, whatever the country.
    let lacking = Later {
        parcels: first_edition()
            .into_iter()
            .filter(|pnu| ![lot(99, 1), lot(99, 2)].contains(pnu))
            .collect(),
        rows: registered("2099-09-01"),
    };
    let still = Later {
        parcels: lacking.parcels.clone(),
        rows: registered("2099-10-01"),
    };
    let back = Later {
        parcels: first_edition(),
        rows: registered("2099-11-01"),
    };
    let editions = [
        ("p-209909", lacking),
        ("p-209910", still),
        ("p-209911", back),
    ];
    let found = served_after(&editions[..2], Some("p-209906"))?;
    assert_eq!(found.edition, "p-209906");
    assert_eq!(found.passed_over.len(), 2, "{:?}", found.passed_over);
    assert_eq!(found.passed_over[0].1, "시도 99 lacks 2 of 100 places");
    assert_eq!(
        served_after(&editions, Some("p-209906"))?.edition,
        "p-209911"
    );
    Ok(())
}

#[test]
fn a_renumbered_region_and_a_merged_lot_lose_no_place() -> anyhow::Result<()> {
    // Every lot of 98 is 97's from the next edition, under its own id; one lot of 99 closes.
    let day = "2099-09-01";
    let mut rows = vec![
        (
            "historic",
            format!("id-{}", lot(99, 1)),
            lot(99, 1),
            "",
            day,
        ),
        ("current", "id-new".to_owned(), lot(99, 900), day, ""),
    ];
    for n in 0..4 {
        let id = format!("id-{}", lot(98, n));
        rows.push(("historic", id.clone(), lot(98, n), "", day));
        rows.push(("current", id, lot(97, n), day, ""));
    }
    let parcels = (0..4)
        .map(|n| lot(97, n))
        .chain((0..100).filter(|n| *n != 1).map(|n| lot(99, n)))
        .collect();
    let found = served_after(&[("p-209909", Later { parcels, rows })], None)?;
    assert_eq!(found.edition, "p-209909", "{:?}", found.passed_over);
    // The same edition with nobody to say where 98 went: its places are lost, all of them.
    let parcels = (0..100).map(|n| lot(99, n)).collect();
    let rows = registered(day).split_off(1);
    let found = served_after(&[("p-209909", Later { parcels, rows })], None)?;
    assert_eq!(found.edition, "p-209906");
    assert_eq!(found.passed_over[0].1, "시도 98 lacks 4 of 4 places");
    Ok(())
}

/// Every id the earlier chain holds current ends at one id of this chain. One this chain holds
/// current is kept. The others are redirected to this chain's id of the same PNU: one only the
/// earlier chain registered (it issued one where this chain carried an older one), and one it carried
/// on a link this chain does not make, which this chain closed. One this chain redirected before, or
/// one on a PNU this chain holds no id for, writes nothing.
#[test]
fn every_id_the_earlier_chain_holds_current_ends_at_one_id_of_this_chain() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO registry_region VALUES
           ('A', '9999910100100010000', 'current', '2099-06-01', NULL, NULL, 'synthetic__parcel-209906'),
           ('C', '9999910100100030000', 'current', '2099-06-01', NULL, NULL, 'synthetic__parcel-209906'),
           ('E', '9999910100100050000', 'current', '2099-06-01', NULL, NULL, 'synthetic__parcel-209906'),
           ('H', '9999920100100060000', 'current', '2099-06-01', NULL, NULL, 'synthetic__parcel-209906'),
           ('G', '9999920100100060000', 'redirected', '2099-06-01', NULL, 'H', 'synthetic__parcel-209906');
         INSERT INTO registry_earlier VALUES
           ('A', '9999910100100010000', 'current', '2099-06-01', NULL, NULL),
           ('A', '9999910100100010000', 'historic', NULL, '2099-09-01', NULL),
           ('B', '9999920100100010000', 'current', '2099-09-01', NULL, NULL),
           ('C', '9999910100100030000', 'current', '2099-06-01', NULL, NULL),
           ('D', '9999910100100040000', 'current', '2099-09-01', NULL, NULL),
           ('E', '9999910100100050000', 'current', '2099-06-01', NULL, NULL),
           ('E', '9999910100100050000', 'historic', NULL, '2099-09-01', NULL),
           ('E', '9999920100100050000', 'current', '2099-09-01', NULL, NULL),
           ('G', '9999920100100060000', 'current', '2099-06-01', NULL, NULL);
         -- this chain's advance carried A from its old number to the new one, and closed E, whose
         -- new number takes a fresh id F
         CREATE TEMP TABLE registry_rows (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR, \
         valid_to VARCHAR, redirect_to VARCHAR, method VARCHAR);
         INSERT INTO registry_rows (parcel_id, pnu, status, valid_from, valid_to, redirect_to) VALUES
           ('A', '9999910100100010000', 'historic', NULL, '2099-09-01', NULL),
           ('A', '9999920100100010000', 'current', '2099-09-01', NULL, NULL),
           ('E', '9999910100100050000', 'historic', NULL, '2099-09-01', NULL),
           ('F', '9999920100100050000', 'current', '2099-09-01', NULL, NULL);",
    )?;
    run_step(&stage, "earlier", "2099-09-01")?;
    let redirect = |id: &str, pnu: &str, to: &str| {
        (
            id.to_owned(),
            pnu.to_owned(),
            "redirected".to_owned(),
            Some("2099-09-01".to_owned()),
            None,
            Some(to.to_owned()),
        )
    };
    assert_eq!(
        staged_rows(&stage, "registry_earlier_redirects")?,
        BTreeSet::from([
            redirect("B", "9999920100100010000", "A"),
            redirect("E", "9999920100100050000", "F"),
        ])
    );
    assert_eq!(count(&stage, "registry_earlier_kept")?, 1);
    assert_eq!(count(&stage, "registry_rows")?, 6);
    Ok(())
}

/// This chain has caught up once it has registered, in every 시도 the earlier chain holds, the same
/// edition or a later one; a reader takes it then only once readers take it at all.
#[test]
fn a_reader_takes_this_chain_once_it_has_caught_up_and_readers_take_it() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE chains (pnu VARCHAR, to_snapshot_id VARCHAR, id_rules_version VARCHAR);
         INSERT INTO chains VALUES
           ('9999910100100010000', 'synthetic__parcel-209906', '{EARLIER_ID_RULES_VERSION}'),
           ('9999910100100010000', 'synthetic__parcel-209909', '{EARLIER_ID_RULES_VERSION}'),
           ('9999910100100010000', 'synthetic__parcel-209906', '{ID_RULES_VERSION}');"
    ))?;
    let through = [
        "synthetic__parcel-209906".to_owned(),
        "synthetic__parcel-209909".to_owned(),
    ];
    assert!(!caught_up(connection, "chains", &through)?);
    // As of 209906 the earlier chain holds nothing this one lacks.
    assert!(caught_up(connection, "chains", &through[..1])?);
    connection.execute_batch(&format!(
        "INSERT INTO chains VALUES ('9999910100100010000', 'synthetic__parcel-209909', '{ID_RULES_VERSION}')"
    ))?;
    assert!(caught_up(connection, "chains", &through)?);
    // Caught up, a reader takes the chain readers take.
    assert_eq!(
        read_rules_version(connection, "chains", &through)?,
        READ_ID_RULES_VERSION
    );
    assert_eq!(
        read_rules_version(connection, "chains", &through[..1])?,
        READ_ID_RULES_VERSION
    );
    Ok(())
}

fn lineage(value: &Value) -> anyhow::Result<Vec<LineageRow>> {
    list(value, "lineage rows")?
        .iter()
        .map(|row| {
            Ok(LineageRow {
                predecessor_pnu: text(&row[0]),
                successor_pnu: text(&row[1]).context("successor")?,
                relation: text(&row[2]).context("relation")?,
                grade: text(&row[3]).context("grade")?,
                evidence_kind: text(&row[4]),
                evidence_ref: text(&row[5]),
                derived_at_micros: None,
                from_snapshot_id: text(&row[6]).context("from")?,
                to_snapshot_id: text(&row[7]).context("to")?,
            })
        })
        .collect()
}

#[test]
fn the_fingerprint_is_the_one_the_queue_showed_a_steward() -> anyhow::Result<()> {
    for case in list(&answers()?["fingerprints"], "fingerprints")? {
        let rows = lineage(&case["rows"])?;
        let derived = rows.iter().collect::<Vec<_>>();
        assert_eq!(
            Some(fingerprint(&derived)?),
            text(&case["etag"]),
            "{}",
            case["candidates"]
        );
    }
    Ok(())
}

#[test]
fn a_standing_decision_replaces_the_derived_rows_and_a_lapsed_one_is_not_read() -> anyhow::Result<()>
{
    for case in list(&answers()?["steward"], "steward cases")? {
        // As the SQL hands the rows over and as Python wrote the answer: in one order.
        let key = |row: &LineageRow| {
            (
                row.predecessor_pnu.clone(),
                row.successor_pnu.clone(),
                row.grade.clone(),
                row.evidence_kind.clone(),
                row.evidence_ref.clone(),
            )
        };
        let mut found = steward_resolved(&lineage(&case["rows"])?)?;
        found.sort_by_key(key);
        let mut expected = lineage(&case["resolved"])?;
        expected.sort_by_key(key);
        assert_eq!(found, expected, "{}", case["what"]);
    }
    Ok(())
}

#[test]
fn the_run_id_is_the_one_python_made_of_the_same_inputs() -> anyhow::Result<()> {
    for case in list(&answers()?["run_ids"], "run ids")? {
        let strings = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .map(|items| items.iter().filter_map(text).collect())
                .unwrap_or_default()
        };
        let mode = match case[3].as_str() {
            Some("bootstrap") => Mode::Bootstrap,
            Some("advance") => Mode::Advance,
            _ => Mode::Upgrade,
        };
        let request = StepRequest {
            to_snapshot: text(&case[0]).context("to")?,
            to_date: "2099-09-01".to_owned(),
            to_sido: strings(&case[2]),
            from_sido: None,
            from_snapshot: text(&case[1]),
            bootstrap: mode == Mode::Bootstrap,
        };
        let found = run_id(
            &request,
            &strings(&case[2]),
            mode,
            &strings(&case[4]),
            case[5].as_u64().context("registry rows")?,
        )?;
        assert_eq!(Some(found), text(&case[6]));
    }
    Ok(())
}
