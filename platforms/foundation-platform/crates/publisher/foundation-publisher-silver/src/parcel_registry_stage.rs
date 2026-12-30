//! The next step of `silver.parcel_registry` on `DuckDB`.
//!
//! It was the Spark job `parcel_registry_to_silver.py` over `parcel_registry_frames.py`. The
//! registry is append-only and every row names the edition it registered, so it is read **as of
//! an edition**: the rows of that edition and of the ones before it. From what that holds for a
//! region the step is one of three: `bootstrap` (nothing yet: every parcel of the edition gets
//! its id), `advance` (no row registers the edition yet: ids are carried across the strong
//! identity links of `silver.parcel_lineage`, other new parcels get fresh ids, vanished ones
//! close; the parcels both editions hold write nothing) or `upgrade` (the edition is registered:
//! a lineage that got stronger redirects the interim ids). Before anything is appended the result
//! is folded and checked: every parcel of the edition must carry exactly one current id.
//!
//! A fourth step is asked by name ([`StepRequest::ledger`]): `ledger` adds the lots only the land and forest
//! ledger holds, once for each edition and region ([`ledger_run_id`]). Every release of the registry is built through to every
//! table and document of a place, so the lots come in with the edition's own.
//!
//! The joins are `parcel_registry_stage/step.sql`. What is not a set rule is here: the
//! lineage rows of the parcels a steward decided (`steward_resolved`), the run's id, and which
//! regions a run takes (`missing_regions`, `advance_groups`).
//!
//! Every row names the rules of its chain of ids (`id_rules_version`): the stage reads and writes
//! only [`ID_RULES_VERSION`]'s rows, and so does every reader of the registry. The rows of rules
//! before it stay in the table and nothing reads them.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::acceptance_gates;
use lakehouse_domain::{
    LakehouseTableContract, LEDGER_ONLY_METHOD, SILVER_LAND_FOREST_LEDGER,
    SILVER_LAND_TRANSFER_HISTORY,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::duckdb_parquet_stage::{
    column_names, count, epoch, literal, with_contract_columns, DuckDbParquetStage,
    LAKEHOUSE_CATALOG,
};
use crate::lineage_steward_read::GRADES;
use crate::parcel_lineage_stage::{
    derive, link_methods, load_inputs_between, LineageGroup, LineagePins,
};

/// The table this step appends to.
pub const TABLE: lakehouse_domain::TableName = lakehouse_domain::SILVER_PARCEL_REGISTRY.table_name;
/// The cadastral parcels, an edition per `source_snapshot_id`.
pub const BOUNDARY_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The lineage between two editions.
pub const LINEAGE_TABLE: lakehouse_domain::TableName = crate::parcel_lineage_stage::LINEAGE_TABLE;
/// The lineage's run markers, read with it (`current_lineage`).
pub const LINEAGE_RUN_TABLE: lakehouse_domain::TableName =
    crate::parcel_lineage_stage::LINEAGE_RUN_TABLE;
/// The rules of the chain of ids this stage reads and writes (`id_rules_version`).
///
/// `v2` carries an id over the current lineage
/// ([`crate::parcel_lineage_stage::current_lineage`]) and its stewards' decisions alone, along the four
/// official relations (`step.sql`'s `carry`). A chain reads only its own rows.
pub const ID_RULES_VERSION: &str = "parcel-identity.v2";

/// The share of one 시군구's places an edition may lose, and the fewest lost that judge it.
const SIGUNGU_LOSS_GATE: &str = "parcel_edition_sigungu_loss";
const STEP_SQL: &str = include_str!("parcel_registry_stage/step.sql");
const LINEAGE_COLUMNS: &str =
    "predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref, \
                               derived_at_utc, from_snapshot_id, to_snapshot_id";
const REGISTRY_ROW: &str = "parcel_id, pnu, status, valid_from, valid_to, redirect_to";
const STEWARD: &str = "steward";

/// The part of `step.sql` named `name`.
fn step(name: &str) -> anyhow::Result<&'static str> {
    sql_step(STEP_SQL, name)
}

/// The part named `name` of an SQL text whose parts are split by `-- step:` lines.
pub(crate) fn sql_step(text: &'static str, name: &str) -> anyhow::Result<&'static str> {
    let marker = format!("\n-- step: {name}\n");
    let (_, rest) = text
        .split_once(&marker)
        .with_context(|| format!("the SQL has no {name} step"))?;
    Ok(rest
        .split_once("\n-- step: ")
        .map_or(rest, |(body, _)| body))
}

// `{to_date}` and `{grades}` are placeholders of the SQL text, not format arguments.
#[allow(clippy::literal_string_with_formatting_args)]
fn run_step(stage: &DuckDbParquetStage, name: &str, to_date: &str) -> anyhow::Result<()> {
    // The grades as a DuckDB list, strongest first: `step.sql` ranks a grade by its place in it (SSOT 28).
    let grades = format!("['{}']", GRADES.join("', '"));
    stage
        .connection()
        .execute_batch(
            &step(name)?
                .replace("{to_date}", to_date)
                .replace("{grades}", &grades)
                .replace("{ledger_only}", LEDGER_ONLY_METHOD),
        )
        .with_context(|| format!("DuckDB failed the registry's {name} step"))
}

/// The key ranges of a region's 시도 on `pnu`, a predicate the scans skip files by.
fn sido_ranges(prefixes: &[String]) -> anyhow::Result<String> {
    foundation_shared_kernel::pnu::sidos_range("pnu", prefixes)
        .with_context(|| format!("{prefixes:?} is no list of two-digit 시도 prefixes"))
}

/// `YYYY-MM-DD`.
fn is_day(text: &str) -> bool {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok() && text.len() == 10
}

/// A snapshot id as the editions spell it: letters, digits, `_`, `-`, `.`.
fn is_snapshot_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// `edition` and the editions before it among `editions` ([`editions`]), oldest first.
#[must_use]
pub fn editions_through(editions: &[String], edition: &str) -> Vec<String> {
    editions
        .iter()
        .filter(|id| id.as_str() <= edition)
        .cloned()
        .collect()
}

/// The editions `boundaries` (`silver.parcel_boundary` as a relation) holds, oldest first: a
/// snapshot id ends in its `YYYYMM`, so the ids order as their editions do.
///
/// # Errors
/// `DuckDB` fails the read, or an id is not spelled as an edition's.
pub fn editions(connection: &duckdb::Connection, boundaries: &str) -> anyhow::Result<Vec<String>> {
    let editions = connection
        .prepare(&format!(
            "SELECT DISTINCT source_snapshot_id FROM {boundaries} \
             WHERE source_snapshot_id IS NOT NULL ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the editions")?;
    for id in &editions {
        ensure!(is_snapshot_id(id), "{id:?} is no snapshot id");
    }
    Ok(editions)
}

/// The 시도 of `edition` no row of `registry` registers it in: none once it is registered whole.
///
/// # Errors
/// `DuckDB` fails the read.
pub fn unregistered_sidos(
    connection: &duckdb::Connection,
    registry: &str,
    boundaries: &str,
    edition: &str,
) -> anyhow::Result<Vec<String>> {
    let edition = literal(edition);
    connection
        .prepare(&format!(
            "SELECT DISTINCT substr(pnu, 1, 2) AS sido FROM {boundaries} \
             WHERE source_snapshot_id = {edition} AND pnu IS NOT NULL \
               AND substr(pnu, 1, 2) NOT IN (SELECT DISTINCT substr(pnu, 1, 2) FROM {registry} \
                 WHERE to_snapshot_id = {edition} AND pnu IS NOT NULL) ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the regions an edition is not registered in")
}

/// Whether the registry holds `edition` whole ([`unregistered_sidos`]).
fn holds_whole(
    connection: &duckdb::Connection,
    registry: &str,
    boundaries: &str,
    edition: &str,
) -> anyhow::Result<bool> {
    Ok(unregistered_sidos(connection, registry, boundaries, edition)?.is_empty())
}

/// Which edition is served, and why each later one is not.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Served {
    /// The served edition's snapshot id.
    pub edition: String,
    /// `(edition, why)` of every edition after it.
    pub passed_over: Vec<(String, String)>,
}

/// The newest edition the registry holds whole, by its present rules ([`ID_RULES_VERSION`]), and that
/// lost no region's places.
///
/// From `from` (the oldest edition when none, or when the registry does not hold `from` whole: an
/// edition no reader may start from) each later edition is held against the last one that
/// passed: per 시도 of that one, its places that are still current as of the later edition and whose
/// parcel the later edition lacks. A renumbered parcel's place is under its new number by then and a
/// merged or closed one is no longer current, so neither counts; a 시도 past `max_loss` of its
/// parcels passes the edition over (202610 lacked 92,336 parcels of 48, 0.2% of the country), and so
/// does a 시군구 past [`SIGUNGU_LOSS_GATE`].
///
/// # Errors
/// `DuckDB` fails a read, or no edition is registered whole.
pub fn served(
    connection: &duckdb::Connection,
    registry: &str,
    boundaries: &str,
    from: Option<&str>,
    max_loss: f64,
) -> anyhow::Result<Served> {
    connection.execute_batch(step("macros")?)?;
    let registry = &format!(
        "(SELECT * FROM {registry} WHERE id_rules_version = {})",
        literal(ID_RULES_VERSION)
    );
    let editions = editions(connection, boundaries)?;
    let from = match from {
        Some(from) if !holds_whole(connection, registry, boundaries, from)? => None,
        from => from,
    };
    let mut found = Served::default();
    for edition in editions
        .iter()
        .filter(|id| from.is_none_or(|from| id.as_str() >= from))
    {
        let waiting = unregistered_sidos(connection, registry, boundaries, edition)?;
        if !waiting.is_empty() {
            found.passed_over.push((
                edition.clone(),
                format!("the registry lacks it in 시도 {}", waiting.join(", ")),
            ));
            continue;
        }
        let lost = if found.edition.is_empty() {
            Vec::new()
        } else {
            let through = editions_through(&editions, edition);
            lost_places(
                connection,
                registry,
                boundaries,
                &found.edition,
                edition,
                &through,
            )?
        };
        let past = past_limits(&lost, max_loss)?;
        if past.is_empty() {
            found = Served {
                edition: edition.clone(),
                passed_over: Vec::new(),
            };
        } else {
            found.passed_over.push((edition.clone(), past.join("; ")));
        }
    }
    ensure!(
        !found.edition.is_empty(),
        "no parcel edition is registered whole: {:?}",
        found.passed_over
    );
    Ok(found)
}

/// Why an edition that lost `lost` ([`lost_places`]) is not served: each 시도 past `max_loss` of its parcels, and
/// each 시군구 past [`SIGUNGU_LOSS_GATE`], a broken file a large 시도 hides.
#[allow(clippy::cast_precision_loss)] // parcel counts far below 2^52
fn past_limits(lost: &[(String, i64, i64)], max_loss: f64) -> anyhow::Result<Vec<String>> {
    let share = acceptance_gates::threshold(SIGUNGU_LOSS_GATE, "lost_share")?;
    let fewest = acceptance_gates::argument(SIGUNGU_LOSS_GATE, "min_lost_parcels")?;
    let mut sidos = BTreeMap::<&str, (i64, i64)>::new();
    for (sigungu, missing, held) in lost {
        let sido = sidos.entry(&sigungu[..2]).or_default();
        *sido = (sido.0 + missing, sido.1 + held);
    }
    let reason = |region: &str, code: &str, missing: i64, held: i64| {
        format!("{region} {code} lacks {missing} of {held} places")
    };
    Ok(sidos
        .iter()
        .filter(|(_, (missing, held))| *missing as f64 > max_loss * *held as f64)
        .map(|(sido, (missing, held))| reason("시도", sido, *missing, *held))
        .chain(
            lost.iter()
                .filter(|(_, missing, held)| {
                    *missing as f64 > fewest && !share.admits(*missing as f64 / *held as f64)
                })
                .map(|(sigungu, missing, held)| reason("시군구", sigungu, *missing, *held)),
        )
        .collect())
}

/// `(시군구, places lost, parcels held)` of each 시군구 of `held`, a place lost being one current as of `edition`
/// (`through` it) whose parcel `edition` lacks.
fn lost_places(
    connection: &duckdb::Connection,
    registry: &str,
    boundaries: &str,
    held: &str,
    edition: &str,
    through: &[String],
) -> anyhow::Result<Vec<(String, i64, i64)>> {
    let (held, edition) = (literal(held), literal(edition));
    let through = through
        .iter()
        .map(|id| literal(id))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE edition_gone AS \
           SELECT DISTINCT pnu FROM {boundaries} WHERE source_snapshot_id = {held} AND pnu IS NOT NULL \
             AND pnu NOT IN (SELECT pnu FROM {boundaries} WHERE source_snapshot_id = {edition} AND pnu IS NOT NULL); \
         CREATE OR REPLACE TEMP TABLE edition_gone_rows AS \
           SELECT {REGISTRY_ROW} FROM {registry} WHERE to_snapshot_id IN ({through}) \
             AND pnu IN (SELECT pnu FROM edition_gone);"
    ))?;
    connection
        .prepare(&format!(
            "WITH held AS (SELECT substr(pnu, 1, 5) AS sigungu, count(DISTINCT pnu) AS n FROM {boundaries} \
               WHERE source_snapshot_id = {held} AND pnu IS NOT NULL GROUP BY 1), \
             lost AS (SELECT substr(pnu, 1, 5) AS sigungu, count(*) AS n \
               FROM registry_current_ids('edition_gone_rows') GROUP BY 1) \
             SELECT sigungu, coalesce(lost.n, 0), held.n FROM held LEFT JOIN lost USING (sigungu) ORDER BY sigungu"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the places an edition lacks")
}

/// The rows of this chain ([`ID_RULES_VERSION`]) in the registry at the run's pin, and the parcels
/// at theirs, as the relations [`editions`], [`unregistered_sidos`] and [`served`] read.
///
/// # Errors
/// A pin names no snapshot `DuckDB` reads.
pub fn relations(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pins: Pins,
) -> anyhow::Result<(String, String)> {
    Ok((
        registry_source(stage, contract, pins.registry, ID_RULES_VERSION)?,
        crate::duckdb_parquet_stage::table_at(
            BOUNDARY_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(pins.boundaries),
        )?,
    ))
}

/// The rows of the chain `rules` in the registry at `head`, as a relation of the contract's columns;
/// an empty one when the table has no snapshot yet.
fn registry_source(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
    rules: &str,
) -> anyhow::Result<String> {
    let Some(head) = head else {
        let typed = contract
            .columns
            .iter()
            .map(|column| {
                let sql_type = if column.logical_type == "timestamp" {
                    "TIMESTAMPTZ"
                } else {
                    "VARCHAR"
                };
                format!("CAST(NULL AS {sql_type}) AS {}", column.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(format!("(SELECT {typed} WHERE false)"));
    };
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    Ok(format!(
        "(SELECT * FROM {} WHERE id_rules_version = {})",
        with_contract_columns(stage.connection(), contract, &pinned)?,
        literal(rules)
    ))
}

/// The edition's parcels at `pin` (`silver.parcel_boundary`).
fn boundaries(pin: i64, snapshot: &str) -> anyhow::Result<String> {
    ensure!(is_snapshot_id(snapshot), "{snapshot:?} is no snapshot id");
    Ok(format!(
        "(SELECT pnu FROM {} WHERE source_snapshot_id = {})",
        crate::duckdb_parquet_stage::table_at(
            BOUNDARY_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(pin)
        )?,
        literal(snapshot)
    ))
}

/// The check step's problems, by kind and then by the PNU or id each names.
const PROBLEMS: &str = "SELECT problem, kind FROM registry_problems ORDER BY kind, subject";

fn text_rows(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<(String, i64)>> {
    let mut found = stage.connection().prepare(query)?;
    let rows = found
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Where the step's inputs are read: the heads the run pinned.
#[derive(Clone, Copy, Debug)]
pub struct Pins {
    /// `silver.parcel_registry`; none while the table has no snapshot.
    pub registry: Option<i64>,
    /// `silver.parcel_boundary`.
    pub boundaries: i64,
    /// `silver.parcel_lineage`; none while the table has no snapshot.
    pub lineage: Option<i64>,
    /// `silver.land_forest_ledger`, which an advance reads for the parcels the edition lacks; none
    /// while the table has no snapshot.
    pub ledger: Option<i64>,
    /// `silver.parcel_lineage_run`; none while the table has no snapshot.
    pub lineage_run: Option<i64>,
}

/// The lineage as every reader reads it, at the run's pins (`current_lineage`).
fn current_lineage_at(lineage: i64, pins: Pins) -> anyhow::Result<String> {
    let runs = pins
        .lineage_run
        .map(|pin| {
            crate::duckdb_parquet_stage::table_at(
                LINEAGE_RUN_TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(pin),
            )
        })
        .transpose()?;
    Ok(crate::parcel_lineage_stage::current_lineage(
        &crate::duckdb_parquet_stage::table_at(
            LINEAGE_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(lineage),
        )?,
        runs.as_deref(),
    ))
}

// --- which regions -------------------------------------------------------------------------------

/// The edition's 시도 the registry as of it holds nothing for, with their parcel counts.
///
/// Smallest first (`--probe-missing`): a run that stops at its time limit has
/// registered as many regions as it could, and the next run takes the rest.
///
/// # Errors
/// `DuckDB` fails a read.
pub fn missing_regions(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pins: Pins,
    snapshot: &str,
    through: &[String],
) -> anyhow::Result<Vec<(String, i64)>> {
    let registry = registry_source(stage, contract, pins.registry, ID_RULES_VERSION)?;
    let through = through
        .iter()
        .map(|id| literal(id))
        .collect::<Vec<_>>()
        .join(", ");
    text_rows(
        stage,
        &format!(
            "SELECT sido, n FROM (SELECT substr(pnu, 1, 2) AS sido, count(DISTINCT pnu) AS n FROM {} GROUP BY 1) \
             WHERE sido NOT IN (SELECT DISTINCT substr(pnu, 1, 2) FROM {registry} WHERE to_snapshot_id IN ({through})) \
             ORDER BY n, sido",
            boundaries(pins.boundaries, snapshot)?
        ),
    )
    .context("DuckDB failed to read the regions the registry does not hold")
}

/// One region an advance reads together: the 시도 of the new edition it registers, the 시도 it
/// reads the registry of, the edition it advances from, and the new edition's parcels there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdvanceRegion {
    /// 시도 of the edition, comma-joined.
    pub to_sido: String,
    /// 시도 the registry is read for, comma-joined.
    pub from_sido: String,
    /// The edition the region advances from.
    pub from_snapshot: String,
    /// The edition's parcels in `to_sido`.
    pub parcels: i64,
}

/// The regions one advance must read together (`parcel_registry_frames.advance_groups`).
///
/// The 시도 a link joins (predecessor 시도 → successor 시도, 29·46 → 12 on 2026-07-01) are one
/// region, every other 시도 its own. Each is (to 시도, from 시도), comma-joined, in name order.
#[must_use]
pub fn advance_groups(
    links: &[(String, String)],
    to_sido: &[String],
    from_sido: &[String],
) -> Vec<(String, String)> {
    let groups = crate::connected_groups::connected_groups(
        to_sido.iter().chain(from_sido).map(String::as_str),
        links,
    );
    let to_set = to_sido.iter().collect::<BTreeSet<_>>();
    let read_set = from_sido.iter().chain(to_sido).collect::<BTreeSet<_>>();
    let join = |members: &BTreeSet<String>, keep: &BTreeSet<&String>| {
        members
            .iter()
            .filter(|sido| keep.contains(sido))
            .cloned()
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut out = groups
        .iter()
        .filter_map(|members| {
            let to = join(members, &to_set);
            (!to.is_empty()).then(|| (to, join(members, &read_set)))
        })
        .collect::<Vec<_>>();
    out.sort();
    out
}

/// The regions of `snapshot` no registry row registers yet, smallest first
/// (`--probe-advance`).
///
/// A region advances from the newest edition registered in it, over the lineage pair from that
/// edition. A region whose pair has no lineage yet is left out: advancing it would issue every
/// renumbered parcel a fresh id.
///
/// # Errors
/// `DuckDB` fails a read.
pub fn advance_regions(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pins: Pins,
    snapshot: &str,
    through: &[String],
) -> anyhow::Result<Vec<AdvanceRegion>> {
    let Some(lineage_pin) = pins.lineage else {
        return Ok(Vec::new());
    };
    let registry = registry_source(stage, contract, pins.registry, ID_RULES_VERSION)?;
    let through_list = through
        .iter()
        .map(|id| literal(id))
        .collect::<Vec<_>>()
        .join(", ");
    let to = literal(snapshot);
    let to_counts = text_rows(
        stage,
        &format!(
            "SELECT substr(pnu, 1, 2), count(DISTINCT pnu) FROM {} GROUP BY 1 ORDER BY 1",
            boundaries(pins.boundaries, snapshot)?
        ),
    )?
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    let connection = stage.connection();
    // Per 시도: the newest edition registered there, and whether this edition is registered.
    let mut newest = connection.prepare(&format!(
        "SELECT substr(pnu, 1, 2), max(to_snapshot_id), bool_or(to_snapshot_id = {to}) FROM {registry} \
         WHERE to_snapshot_id IN ({through_list}) GROUP BY 1 ORDER BY 1"
    ))?;
    let registered = newest
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let held = registered
        .iter()
        .filter(|(_, _, holds)| *holds)
        .map(|(sido, _, _)| sido.clone())
        .collect::<BTreeSet<_>>();
    let lineage = current_lineage_at(lineage_pin, pins)?;
    let mut pairs = connection.prepare(&format!(
        "SELECT DISTINCT from_snapshot_id FROM {lineage} WHERE to_snapshot_id = {to}"
    ))?;
    let pairs = pairs
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut sides = connection.prepare(&format!(
        "SELECT DISTINCT from_snapshot_id, substr(predecessor_pnu, 1, 2), substr(successor_pnu, 1, 2) FROM {lineage} \
         WHERE to_snapshot_id = {to} AND coalesce(predecessor_pnu, '') <> '' \
           AND substr(predecessor_pnu, 1, 2) <> substr(successor_pnu, 1, 2)"
    ))?;
    let sides = sides
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let to_sido = to_counts.keys().cloned().collect::<Vec<_>>();
    let sources = registered
        .iter()
        .map(|(_, source, _)| source.clone())
        .filter(|source| source != snapshot)
        .collect::<BTreeSet<_>>();
    let mut waiting = Vec::new();
    for source in sources {
        let from_sido = registered
            .iter()
            .filter(|(_, newest, _)| *newest == source)
            .map(|(sido, _, _)| sido.clone())
            .collect::<Vec<_>>();
        let links = sides
            .iter()
            .filter(|(from, _, _)| *from == source)
            .map(|(_, a, b)| (a.clone(), b.clone()))
            .collect::<Vec<_>>();
        for (to, read) in advance_groups(&links, &to_sido, &from_sido) {
            if to.split(',').any(|sido| held.contains(sido)) || !pairs.contains(&source) {
                continue;
            }
            let parcels = to.split(',').map(|sido| to_counts[sido]).sum();
            waiting.push(AdvanceRegion {
                to_sido: to,
                from_sido: read,
                from_snapshot: source.clone(),
                parcels,
            });
        }
    }
    waiting.sort_by(|a, b| (a.parcels, &a.to_sido).cmp(&(b.parcels, &b.to_sido)));
    Ok(waiting)
}

/// The regions the ledger's lots are added in once `through`'s last edition is registered whole.
///
/// Each 시도 of it, with the 시도 its places stood under in an edition before (29, 46 → 12), where a lot that ended may
/// have had its last number.
///
/// # Errors
/// `DuckDB` fails a read.
pub fn ledger_regions(
    stage: &DuckDbParquetStage,
    pins: Pins,
    through: &[String],
) -> anyhow::Result<Vec<(String, String)>> {
    let (Some(lineage), Some(edition)) = (pins.lineage, through.last()) else {
        return Ok(Vec::new());
    };
    let of_edition = text_rows(
        stage,
        &format!(
            "SELECT DISTINCT substr(pnu, 1, 2), 0 FROM {} ORDER BY 1",
            boundaries(pins.boundaries, edition)?
        ),
    )?
    .into_iter()
    .map(|(sido, _)| sido)
    .collect::<Vec<_>>();
    let through = through
        .iter()
        .map(|id| literal(id))
        .collect::<Vec<_>>()
        .join(", ");
    let moved = stage
        .connection()
        .prepare(&format!(
            "SELECT DISTINCT substr(predecessor_pnu, 1, 2), substr(successor_pnu, 1, 2) FROM {} \
             WHERE to_snapshot_id IN ({through}) AND coalesce(predecessor_pnu, '') <> '' \
               AND substr(predecessor_pnu, 1, 2) <> substr(successor_pnu, 1, 2)",
            current_lineage_at(lineage, pins)?
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(String, String)>, _>>()?;
    let former = moved
        .iter()
        .map(|(from, _)| from.clone())
        .collect::<Vec<_>>();
    Ok(advance_groups(&moved, &of_edition, &former))
}

// --- a steward's decisions -----------------------------------------------------------------------

/// One lineage row, as the registry reads it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineageRow {
    /// The earlier edition's PNU; none for a row that links nothing.
    pub predecessor_pnu: Option<String>,
    /// The later edition's PNU.
    pub successor_pnu: String,
    /// What happened to the land.
    pub relation: String,
    /// How sure the derivation is.
    pub grade: String,
    /// What the row rests on; `steward` for a person's decision.
    pub evidence_kind: Option<String>,
    /// The evidence; for a steward row, the decision as JSON.
    pub evidence_ref: Option<String>,
    /// The instant its derivation run took, in microseconds; none for a row without one.
    pub derived_at_micros: Option<i64>,
    /// The earlier edition.
    pub from_snapshot_id: String,
    /// The later edition.
    pub to_snapshot_id: String,
}

/// Lowercase hex of `bytes`.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn grade_rank(grade: &str) -> anyhow::Result<usize> {
    GRADES
        .iter()
        .position(|known| *known == grade)
        .with_context(|| format!("{grade:?} is no lineage grade"))
}

/// `(status, candidates_json, evidence_etag)` of one parcel's derived rows
/// (`lineage_review_queue.fingerprint`): exactly what the queue showed a steward.
fn fingerprint(derived: &[&LineageRow]) -> anyhow::Result<String> {
    let mut best = 0;
    for (at, row) in derived.iter().enumerate() {
        if grade_rank(&row.grade)? < grade_rank(&derived[best].grade)? {
            best = at;
        }
    }
    let grade = derived[best].grade.as_str();
    let status = if matches!(grade, "needs_review" | "pending") {
        grade
    } else {
        "sample"
    };
    let mut candidates = Vec::new();
    for (at, row) in derived.iter().enumerate() {
        let Some(predecessor) = row.predecessor_pnu.as_deref().filter(|p| !p.is_empty()) else {
            continue;
        };
        candidates.push((
            grade_rank(&row.grade)?,
            predecessor,
            *row,
            status == "sample" && at == best,
        ));
    }
    // A stable sort, as Python's: equal keys stay in the rows' order.
    candidates.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    // `json.dumps(candidates, ensure_ascii=False, sort_keys=True)`: keys in order, ", " and ": ".
    let text = |value: &str| serde_json::to_string(value);
    let mut parts = Vec::with_capacity(candidates.len());
    for (_, predecessor, row, in_effect) in candidates {
        parts.push(format!(
            "{{\"evidence_kind\": {}, \"evidence_ref\": {}, \"grade\": {}, \"in_effect\": {in_effect}, \"predecessor_pnu\": {}, \"relation\": {}}}",
            text(row.evidence_kind.as_deref().unwrap_or(""))?,
            text(row.evidence_ref.as_deref().unwrap_or(""))?,
            text(&row.grade)?,
            text(predecessor)?,
            text(&row.relation)?,
        ));
    }
    let candidates_json = format!("[{}]", parts.join(", "));
    let digest = Sha256::digest(format!("{status}\n{candidates_json}").as_bytes());
    Ok(hex(&digest))
}

/// A field of the decision a steward row records (its `evidence_ref`, written by the fold).
fn decision_field(row: &LineageRow, name: &str) -> String {
    row.evidence_ref
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|decision| {
            decision
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

/// The lineage rows of the parcels a steward decided, as every consumer must read them
/// (`lineage_review_queue.steward_resolved`).
///
/// For a parcel with a standing decision, that decision replaces the derived rows. A decision
/// stands only on the evidence it was made on: when the parcel's derived rows no longer give the
/// fingerprint it records, it has lapsed and the derived rows are read. Among standing decisions
/// the latest wins. `rows` are already the newest derivation's, without outranked code changes.
///
/// # Errors
/// A row has a grade the lineage does not use.
pub fn steward_resolved(rows: &[LineageRow]) -> anyhow::Result<Vec<LineageRow>> {
    let mut by_successor: BTreeMap<&str, Vec<&LineageRow>> = BTreeMap::new();
    for row in rows {
        by_successor
            .entry(&row.successor_pnu)
            .or_default()
            .push(row);
    }
    let mut resolved = Vec::new();
    for group in by_successor.values() {
        let is_steward = |row: &&&LineageRow| row.evidence_kind.as_deref() == Some(STEWARD);
        let derived = group
            .iter()
            .filter(|row| !is_steward(row))
            .copied()
            .collect::<Vec<_>>();
        let mut standing: Option<&LineageRow> = None;
        if !derived.is_empty() && group.iter().any(|row| is_steward(&row)) {
            let current = fingerprint(&derived)?;
            for steward in group.iter().filter(is_steward) {
                if decision_field(steward, "evidence_etag") != current {
                    continue;
                }
                let key = |row: &LineageRow| {
                    (
                        decision_field(row, "decided_at"),
                        decision_field(row, "decision_id"),
                    )
                };
                // The first of the latest, as Python's `max` keeps.
                if standing.is_none_or(|held| key(steward) > key(held)) {
                    standing = Some(steward);
                }
            }
        }
        match standing {
            Some(decision) => resolved.push(decision.clone()),
            None => resolved.extend(derived.into_iter().cloned()),
        }
    }
    Ok(resolved)
}

// --- the step ------------------------------------------------------------------------------------

/// Which step a region takes: `Ledger` when it is asked ([`StepRequest::ledger`]), else one of the other three, from what
/// the registry as of the edition holds for it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Nothing yet.
    Bootstrap,
    /// Something, but no row of this edition.
    Advance,
    /// Rows of this edition.
    Upgrade,
    /// Rows of this edition, and the lots only the land and forest ledger holds.
    Ledger,
}

impl Mode {
    /// The word the summary and the run id carry.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::Advance => "advance",
            Self::Upgrade => "upgrade",
            Self::Ledger => "ledger",
        }
    }
}

/// What the ledger's step reads besides [`Pins`]: where the links between the registry's numbers and the
/// ledger's come from, and the history that tells a lot's origin.
#[derive(Clone, Copy, Debug)]
pub struct LedgerSources {
    /// The lineage's inputs.
    pub lineage: LineagePins,
    /// `silver.land_transfer_history`.
    pub history: i64,
}

/// What one region's step is asked.
#[derive(Clone, Debug)]
pub struct StepRequest {
    /// The edition to register.
    pub to_snapshot: String,
    /// The day the edition reflects, `YYYY-MM-DD`.
    pub to_date: String,
    /// 시도 of the edition's parcels.
    pub to_sido: Vec<String>,
    /// 시도 the registry held before, when they differ (29, 46 → 12).
    pub from_sido: Option<Vec<String>>,
    /// The edition the lineage runs from (advance, upgrade).
    pub from_snapshot: Option<String>,
    /// Whether the first registration of the region is allowed.
    pub bootstrap: bool,
    /// Asks for the ledger's lots beside the registered edition, read at these heads; none for a step of the edition.
    pub ledger: Option<LedgerSources>,
}

impl StepRequest {
    /// The 시도 the step reads the registry of, in order.
    fn region(&self) -> Vec<String> {
        self.to_sido
            .iter()
            .chain(self.from_sido.iter().flatten())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

/// What a step staged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Step {
    /// The step taken.
    pub mode: Mode,
    /// Rows `registry_staged` holds.
    pub rows: u64,
    /// The edition's parcels in the region.
    pub snapshot_parcels: u64,
    /// The changelog counts of the step (`kept`, `carried`, `issued`, `retired`, `missing`,
    /// `redirected`); after a lineage is read, `lineage_predecessors_unregistered`: its official predecessors the registry has no
    /// row of (step `carry`). Of the ledger's lots, `issued` and `carried` and, of the ones left out, `waiting` for the map to draw
    /// them in place of their former number, `untold` by the history, in a 동 the edition does not draw (`dong_undrawn`) and
    /// `ended` in the registry.
    pub counts: BTreeMap<String, u64>,
    /// The run's id: the same inputs give the same id.
    pub derivation_run_id: String,
}

/// `"parcel-registry-"` and the first 24 hex digits of the SHA-256 of what the run read, as
/// Python's `json.dumps(..., sort_keys=True)` wrote it.
fn run_id(
    request: &StepRequest,
    region: &[String],
    mode: Mode,
    lineage_runs: &[String],
    registry_rows: u64,
) -> anyhow::Result<String> {
    let text = |value: &str| serde_json::to_string(value);
    let list = |values: &[String]| -> anyhow::Result<String> {
        Ok(format!(
            "[{}]",
            values
                .iter()
                .map(|value| text(value))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        ))
    };
    let from = match &request.from_snapshot {
        Some(snapshot) => text(snapshot)?,
        None => "null".to_owned(),
    };
    let seed = format!(
        "{{\"from\": {from}, \"lineage\": {}, \"mode\": {}, \"registry_rows\": {registry_rows}, \"rules\": {}, \"sido\": {}, \"to\": {}}}",
        list(lineage_runs)?,
        text(mode.name())?,
        text(ID_RULES_VERSION)?,
        list(region)?,
        text(&request.to_snapshot)?,
    );
    let digest = Sha256::digest(seed.as_bytes());
    Ok(format!("parcel-registry-{}", &hex(&digest)[..24]))
}

/// The id of the ledger's step of `request`'s edition and region, whatever it reads: the region takes the step once.
///
/// # Errors
/// As the step's.
pub fn ledger_run_id(request: &StepRequest) -> anyhow::Result<String> {
    run_id(request, &request.region(), Mode::Ledger, &[], 0)
}

fn lineage_rows(stage: &DuckDbParquetStage, table: &str) -> anyhow::Result<Vec<LineageRow>> {
    let mut found = stage.connection().prepare(&format!(
        "SELECT predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref, epoch_us(derived_at_utc), \
                from_snapshot_id, to_snapshot_id FROM {table} \
         ORDER BY successor_pnu, derived_at_utc, evidence_kind, grade, predecessor_pnu, evidence_ref"
    ))?;
    let rows = found
        .query_map([], |row| {
            Ok(LineageRow {
                predecessor_pnu: row.get(0)?,
                successor_pnu: row.get(1)?,
                relation: row.get(2)?,
                grade: row.get(3)?,
                evidence_kind: row.get(4)?,
                evidence_ref: row.get(5)?,
                derived_at_micros: row.get(6)?,
                from_snapshot_id: row.get(7)?,
                to_snapshot_id: row.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Resolves the parcels a steward decided and adds their rows to `lineage_resolved`.
fn resolve_stewarded(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    let decided = lineage_rows(stage, "lineage_stewarded")?;
    if decided.is_empty() {
        return Ok(());
    }
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE lineage_decided (predecessor_pnu VARCHAR, successor_pnu VARCHAR, relation VARCHAR,          grade VARCHAR, evidence_kind VARCHAR, evidence_ref VARCHAR, derived_at_micros BIGINT, from_snapshot_id VARCHAR,          to_snapshot_id VARCHAR)",
    )?;
    {
        let mut appender = connection.appender("lineage_decided")?;
        for row in steward_resolved(&decided)? {
            appender.append_row(duckdb::params![
                row.predecessor_pnu,
                row.successor_pnu,
                row.relation,
                row.grade,
                row.evidence_kind,
                row.evidence_ref,
                row.derived_at_micros,
                row.from_snapshot_id,
                row.to_snapshot_id
            ])?;
        }
        appender.flush()?;
    }
    connection
        .execute_batch(
            "INSERT INTO lineage_resolved SELECT predecessor_pnu, successor_pnu, relation, grade, evidence_kind,              evidence_ref, CAST(make_timestamp(derived_at_micros) AS TIMESTAMPTZ), from_snapshot_id, to_snapshot_id FROM lineage_decided",
        )
        .context("DuckDB failed to add the stewards' rows")
}

/// Builds one region's step: `registry_staged` holds the rows to append (the table's columns),
/// checked so that every parcel of the edition carries exactly one current id.
///
/// `through` are the edition's snapshot id and the ones before it ([`editions_through`]).
///
/// # Errors
/// The request is malformed, the region has no parcels in the edition, the registry holds nothing
/// for the region and a bootstrap was not allowed, an advance has no lineage pair to read, the
/// lineage holds identity conflicts, the result would leave a parcel without one current id, or
/// `DuckDB` fails.
pub fn build_step(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pins: Pins,
    request: &StepRequest,
    through: &[String],
    recorded_at: DateTime<Utc>,
) -> anyhow::Result<Step> {
    ensure!(
        is_day(&request.to_date),
        "the edition's day must be YYYY-MM-DD"
    );
    ensure!(
        is_snapshot_id(&request.to_snapshot)
            && request.from_snapshot.as_deref().is_none_or(is_snapshot_id),
        "a snapshot id has characters a snapshot id does not use"
    );
    let region = request.region();
    let read = read_inputs(stage, contract, pins, request, &region, through)?;
    let mode = if request.ledger.is_some() {
        ensure!(
            read.holds_snapshot,
            "the ledger's lots come in beside a registered edition"
        );
        Mode::Ledger
    } else if read.registry_rows == 0 {
        ensure!(
            request.bootstrap,
            "the registry holds nothing for this region; allow a bootstrap for the first registration"
        );
        Mode::Bootstrap
    } else if read.holds_snapshot {
        Mode::Upgrade
    } else {
        ensure!(
            request.from_snapshot.is_some(),
            "advancing to a new snapshot reads its lineage: name the snapshot it runs from"
        );
        Mode::Advance
    };
    let (lineage_runs, counts) = match request.ledger {
        Some(sources) => (Vec::new(), ledger_step(stage, pins, sources, request)?),
        None if mode == Mode::Bootstrap => {
            run_step(stage, "bootstrap", &request.to_date)?;
            (Vec::new(), BTreeMap::new())
        }
        None => carried_step(stage, pins, request, mode)?,
    };
    run_step(stage, "check", &request.to_date)?;
    let problems = text_rows(stage, PROBLEMS)?;
    if !problems.is_empty() {
        let first = problems
            .iter()
            .take(10)
            .map(|(problem, _)| problem.as_str())
            .collect::<Vec<_>>();
        bail!("refusing to register: {}", first.join("; "));
    }
    let derivation_run_id = if mode == Mode::Ledger {
        ledger_run_id(request)?
    } else {
        run_id(request, &region, mode, &lineage_runs, read.registry_rows)?
    };
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE registry_staged AS SELECT {columns} FROM (\
             SELECT {REGISTRY_ROW}, method, {to} AS to_snapshot_id, {rules} AS id_rules_version, {run} AS derivation_run_id, \
                    {at} AS recorded_at_utc FROM registry_rows)",
            columns = column_names(contract).join(", "),
            to = literal(&request.to_snapshot),
            rules = literal(ID_RULES_VERSION),
            run = literal(&derivation_run_id),
            at = epoch(recorded_at),
        ))
        .context("DuckDB failed to stage the registry rows")?;
    Ok(Step {
        mode,
        rows: count(stage, "registry_staged")?,
        snapshot_parcels: read.snapshot_parcels,
        counts,
        derivation_run_id,
    })
}

/// What the registry as of the edition and the edition hold for a region.
struct RegionRead {
    registry_rows: u64,
    snapshot_parcels: u64,
    holds_snapshot: bool,
}

/// `registry_region` and `registry_after` of the request's region.
fn read_inputs(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pins: Pins,
    request: &StepRequest,
    region: &[String],
    through: &[String],
) -> anyhow::Result<RegionRead> {
    let connection = stage.connection();
    connection
        .execute_batch(step("macros")?)
        .context("DuckDB refused the registry's readers")?;
    let through_list = through
        .iter()
        .map(|id| literal(id))
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE registry_region AS SELECT {REGISTRY_ROW}, to_snapshot_id FROM {} \
             WHERE to_snapshot_id IN ({through_list}) AND {region};
             CREATE OR REPLACE TEMP TABLE registry_after AS SELECT DISTINCT pnu FROM {} \
             WHERE {};",
            registry_source(stage, contract, pins.registry, ID_RULES_VERSION)?,
            boundaries(pins.boundaries, &request.to_snapshot)?,
            sido_ranges(&request.to_sido)?,
            region = sido_ranges(region)?,
        ))
        .context("DuckDB failed to read the registry and the edition's parcels")?;
    let snapshot_parcels = count(stage, "registry_after")?;
    ensure!(
        snapshot_parcels > 0,
        "no parcels in {} for {}",
        request.to_snapshot,
        request.to_sido.join(",")
    );
    Ok(RegionRead {
        registry_rows: count(stage, "registry_region")?,
        snapshot_parcels,
        holds_snapshot: count(
            stage,
            &format!(
                "registry_region WHERE to_snapshot_id = {}",
                literal(&request.to_snapshot)
            ),
        )? > 0,
    })
}

/// Why an advance to an edition of `to_date` in `to_sido` cannot read the land and forest ledger
/// yet, or `None` when it can.
///
/// The table has no snapshot, or its newest day in those 시도 is before the edition's (an older
/// ledger cannot tell a closed parcel from a missing one; the table is also empty while it is
/// rebuilt). The lane waits on it.
///
/// # Errors
/// A value is not what a 시도 prefix is, or `DuckDB` fails a read.
pub fn ledger_unready(
    stage: &DuckDbParquetStage,
    pins: Pins,
    to_date: &str,
    to_sido: &[String],
) -> anyhow::Result<Option<String>> {
    let table = SILVER_LAND_FOREST_LEDGER.table_name.as_str();
    let Some(pin) = pins.ledger else {
        return Ok(Some(format!("{table} has no snapshot")));
    };
    let newest: Option<String> = stage
        .connection()
        .query_row(
            &format!(
                "SELECT max(data_reference_date) FROM {} WHERE {}",
                crate::duckdb_parquet_stage::table_at(
                    table,
                    lakehouse_infrastructure::SnapshotPin::head(pin)
                )?,
                crate::parcel_lineage_stage::in_sido("pnu", to_sido)?
            ),
            [],
            |row| row.get(0),
        )
        .context("DuckDB failed to read the ledger's day")?;
    Ok(match newest {
        Some(day) if day.as_str() >= to_date => None,
        Some(day) => Some(format!(
            "{table} is dated {day}, before the edition's {to_date}"
        )),
        None => Some(format!("{table} holds nothing for {}", to_sido.join(","))),
    })
}

/// The numbers `contract`'s table holds a current row of at `pin` (its `current_row_latest`), among `filter`, as the temp
/// table `name`.
fn hold_numbers(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    pin: i64,
    filter: &str,
    name: &str,
) -> anyhow::Result<()> {
    let table = contract.table_name.as_str();
    let connection = stage.connection();
    let source = with_contract_columns(
        connection,
        contract,
        &crate::duckdb_parquet_stage::table_at(
            table,
            lakehouse_infrastructure::SnapshotPin::head(pin),
        )?,
    )?;
    let current = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps versions per key"))?
        .current_rows_sql(&source, &["pnu"], filter);
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {name} AS SELECT DISTINCT pnu FROM ({current});"
        ))
        .with_context(|| format!("DuckDB failed to read {table}"))
}

/// The head of the land and forest ledger, which a step refuses while [`ledger_unready`] names a reason: the lane waits on
/// it before it asks.
fn ledger_head(
    stage: &DuckDbParquetStage,
    pins: Pins,
    request: &StepRequest,
) -> anyhow::Result<i64> {
    if let Some(why) = ledger_unready(stage, pins, &request.to_date, &request.to_sido)? {
        bail!("the ledger cannot tell yet which lots stand: {why}");
    }
    pins.ledger
        .with_context(|| format!("{} has no snapshot", SILVER_LAND_FOREST_LEDGER.table_name))
}

/// The links that carry an id (`registry_carry`) out of `lineage_pair`, with a steward's standing decision in place of the derived
/// rows of its parcel.
fn carrying_links(stage: &DuckDbParquetStage, to_date: &str) -> anyhow::Result<()> {
    run_step(stage, "lineage", to_date)?;
    resolve_stewarded(stage)?;
    run_step(stage, "carry", to_date)?;
    let conflicts = text_rows(
        stage,
        "SELECT successor_pnu, 0 FROM lineage_conflicts ORDER BY 1 LIMIT 20",
    )?;
    if !conflicts.is_empty() {
        let sample = conflicts
            .iter()
            .take(5)
            .map(|(pnu, _)| pnu.as_str())
            .collect::<Vec<_>>();
        bail!(
            "{} identity conflicts in the lineage (e.g. {sample:?}); resolve them before registering ids",
            count(stage, "lineage_conflicts")?
        );
    }
    Ok(())
}

/// The step's changelog counts `names`, and the official predecessors the registry has no row of.
fn changelog(stage: &DuckDbParquetStage, names: &[&str]) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut counts = BTreeMap::new();
    for name in names {
        let value: i64 = stage.connection().query_row(
            &format!("SELECT {name} FROM registry_counts"),
            [],
            |row| row.get(0),
        )?;
        counts.insert((*name).to_owned(), u64::try_from(value)?);
    }
    counts.insert(
        "lineage_predecessors_unregistered".to_owned(),
        count(stage, "lineage_unregistered")?,
    );
    Ok(counts)
}

/// The ledger's step: `registry_rows` from the lots only the land and forest ledger holds.
fn ledger_step(
    stage: &DuckDbParquetStage,
    pins: Pins,
    sources: LedgerSources,
    request: &StepRequest,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let region = sido_ranges(&request.to_sido)?;
    hold_numbers(
        stage,
        &SILVER_LAND_FOREST_LEDGER,
        ledger_head(stage, pins, request)?,
        &region,
        "registry_ledger",
    )?;
    run_step(stage, "unheld", &request.to_date)?;
    hold_numbers(
        stage,
        &SILVER_LAND_TRANSFER_HISTORY,
        sources.history,
        &format!("{region} AND pnu IN (SELECT pnu FROM registry_unheld)"),
        "registry_told",
    )?;
    let group = ledger_group(request);
    let numbers = |table: &str| {
        format!(
            "(SELECT pnu, {} AS source_snapshot_id FROM {table})",
            literal(&request.to_snapshot)
        )
    };
    load_inputs_between(
        stage,
        LAKEHOUSE_CATALOG,
        &group,
        sources.lineage,
        [&numbers("registry_region"), &numbers("registry_ledger")],
    )?;
    ledger_rows(stage, &group)
}

/// What the registry holds and what the ledger holds as the two sides of a derivation: a record since the edition's day links
/// whatever they hold, an older one when each of its numbers is on one side alone.
fn ledger_group(request: &StepRequest) -> LineageGroup {
    LineageGroup {
        from_snapshot_id: request.to_snapshot.clone(),
        to_snapshot_id: request.to_snapshot.clone(),
        from_date: request.to_date.clone(),
        to_date: "9999-12-31".to_owned(),
        from_sido: request.region(),
        to_sido: request.to_sido.clone(),
        from_start: false,
    }
}

/// `registry_rows` of the ledger's step from the inputs [`ledger_step`] reads.
fn ledger_rows(
    stage: &DuckDbParquetStage,
    group: &LineageGroup,
) -> anyhow::Result<BTreeMap<String, u64>> {
    derive(stage.connection(), group, &link_methods()?)?;
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE lineage_pair AS SELECT {LINEAGE_COLUMNS} FROM (\
               SELECT *, NULL::TIMESTAMPTZ AS derived_at_utc, {edition} AS from_snapshot_id, {edition} AS to_snapshot_id \
               FROM links WHERE successor_pnu IN (SELECT pnu FROM registry_told));",
            edition = literal(&group.to_snapshot_id),
        ))
        .context("DuckDB failed to read the links to the ledger's lots")?;
    carrying_links(stage, &group.from_date)?;
    for name in ["current", "closed", "ledger"] {
        run_step(stage, name, &group.from_date)?;
    }
    changelog(
        stage,
        &[
            "issued",
            "carried",
            "waiting",
            "untold",
            "dong_undrawn",
            "ended",
        ],
    )
}

/// `registry_on_ledger`: the PNUs the registry holds current and the edition lacks that the land and
/// forest ledger still holds, among its current rows. A parcel the ledger no longer holds is closed.
fn on_ledger(stage: &DuckDbParquetStage, pins: Pins, request: &StepRequest) -> anyhow::Result<()> {
    hold_numbers(
        stage,
        &SILVER_LAND_FOREST_LEDGER,
        ledger_head(stage, pins, request)?,
        "pnu IN (SELECT pnu FROM registry_current WHERE pnu NOT IN (SELECT pnu FROM registry_after))",
        "registry_on_ledger",
    )
}

/// An advance or an upgrade: `registry_rows` from the lineage pair. Returns the pair's derivation
/// runs and the step's changelog counts.
fn carried_step(
    stage: &DuckDbParquetStage,
    pins: Pins,
    request: &StepRequest,
    mode: Mode,
) -> anyhow::Result<(Vec<String>, BTreeMap<String, u64>)> {
    let connection = stage.connection();
    // An upgrade without a snapshot to run from has no lineage pair to read: nothing grew stronger.
    let from = request.from_snapshot.as_deref().unwrap_or("");
    let Some(pin) = pins.lineage else {
        bail!("{LINEAGE_TABLE} has no snapshot to read the pair from");
    };
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE lineage_read AS SELECT {LINEAGE_COLUMNS}, derivation_run_id \
             FROM {pinned} \
             WHERE from_snapshot_id = {} AND to_snapshot_id = {};
             CREATE OR REPLACE TEMP TABLE lineage_pair AS SELECT {LINEAGE_COLUMNS} FROM lineage_read;",
            literal(from),
            literal(&request.to_snapshot),
            pinned = current_lineage_at(pin, pins)?
        ))
        .context("DuckDB failed to read the lineage pair")?;
    let lineage_runs = text_rows(
        stage,
        "SELECT derivation_run_id, count(*) FROM lineage_read GROUP BY 1 ORDER BY 1",
    )?
    .into_iter()
    .map(|(run, _)| run)
    .collect::<Vec<_>>();
    ensure!(
        mode != Mode::Advance || !lineage_runs.is_empty(),
        "no lineage from {from} to {}: advancing would issue every renumbered parcel a fresh id",
        request.to_snapshot
    );
    carrying_links(stage, &request.to_date)?;
    run_step(stage, "current", &request.to_date)?;
    let names: &[&str] = if mode == Mode::Advance {
        on_ledger(stage, pins, request)?;
        run_step(stage, "advance", &request.to_date)?;
        &[
            "kept",
            "carried",
            "issued",
            "retired",
            "missing",
            "redirected",
        ]
    } else {
        run_step(stage, "closed", &request.to_date)?;
        run_step(stage, "upgrade", &request.to_date)?;
        &["redirected"]
    };
    Ok((lineage_runs, changelog(stage, names)?))
}

#[cfg(test)]
mod tests;
