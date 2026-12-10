//! Derives `silver.parcel_lineage` for one pair of parcel editions and one group of sido prefixes.
//!
//! Which old parcel became which new parcel, and from which official record (root ADR-0113 §1,
//! ADR-0645 §3), in `DuckDB` inside the publisher (root ADR-0559). `inputs.sql` reads the pinned
//! inputs from the lakehouse once; `derive.sql` holds every rule: a lot carried under its 동 pair, a
//! registration conversion both parcels' lines state, a number change the new parcel's line states,
//! and a `VWorld` 30527 parcel record, each a link only when both of its ends have no other
//! counterpart. Which of them make links is `parcel-lineage.contract.json`'s list of methods, each
//! official or inferred; official goes first (root ADR-0645 2026-12-09 addendum). The caller appends
//! the staged file once (`foundation_publisher_core::lakehouse_data_commit`).
//!
//! The run id is the digest of the pins and rules, so a group derived again from the same pins
//! names the same run and the append's re-run guard skips it.

use std::fmt::Write as _;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::{StagedFile, TableShape};
use lakehouse_domain::SILVER_LAND_TRANSFER_RELATION;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::duckdb_parquet_stage::DuckDbParquetStage;

/// The table the derivation appends to.
pub const LINEAGE_TABLE: &str = "silver.parcel_lineage";
/// The marker each derivation leaves per bundle: which run its readers read (root ADR-0645,
/// 2026-12-09 addendum).
pub const LINEAGE_RUN_TABLE: &str = "silver.parcel_lineage_run";
/// The rules a row was derived under; a group is derived once per pair, group and rules version.
///
/// v2 (2026-11-25): the `VWorld` 30527 records are official links (root ADR-0113 §4).
/// v3 (2026-12-09, root ADR-0645 §3): only the links of the contract's methods, each one to one; no
/// grade but `official` and `inferred`, no review item, and the earliest pair's window opens at the
/// start of the history. A row's rules version is this, `+` and the methods that reach its group
/// ([`rules_version`]).
pub const RULES_VERSION: &str = "parcel-lineage.v3";

/// The rows of [`LINEAGE_TABLE`] every reader takes, as a relation (root ADR-0145 and ADR-0645,
/// 2026-12-09 addenda).
///
/// `raw` is the table as `Source::of` or `table_at` names it, `runs` its run markers
/// ([`LINEAGE_RUN_TABLE`]) the same way, none while that table holds no snapshot.
///
/// The table keeps every derivation. A bundle (edition pair and successor 시도) is read as the run
/// its latest marker names, of the markers whose rows `raw` holds in full: a run that made no row
/// leaves the bundle none (its one method switched off), and a marker written after `raw` was pinned
/// is passed over until the rows are read with it. A bundle no marker names yet is read as before
/// markers: the newest derivation of the newest rules (`parcel-lineage.v<N>`, after v3 with `+` and
/// its link methods). The stewards' rows are read beside them. No reader reads the table any other
/// way (`reader_tests.rs`'s guard).
#[must_use]
pub fn current_lineage(raw: &str, runs: Option<&str>) -> String {
    let latest = runs.map_or_else(
        || {
            "(SELECT NULL::VARCHAR AS from_snapshot_id, NULL::VARCHAR AS to_snapshot_id, \
               NULL::VARCHAR AS sido, NULL::VARCHAR AS run_id WHERE false)"
                .to_owned()
        },
        |runs| {
            format!(
                "(SELECT marker.from_snapshot_id, marker.to_snapshot_id, marker.sido, \
                   marker.derivation_run_id AS run_id \
                 FROM {runs} AS marker LEFT JOIN (\
                   SELECT from_snapshot_id, to_snapshot_id, substr(successor_pnu, 1, 2) AS sido, \
                     derivation_run_id, count(*) AS held_rows FROM {raw} GROUP BY ALL) AS held \
                   ON held.from_snapshot_id = marker.from_snapshot_id \
                     AND held.to_snapshot_id = marker.to_snapshot_id AND held.sido = marker.sido \
                     AND held.derivation_run_id = marker.derivation_run_id \
                 WHERE coalesce(held.held_rows, 0) >= marker.row_count \
                 QUALIFY row_number() OVER (PARTITION BY marker.from_snapshot_id, \
                   marker.to_snapshot_id, marker.sido \
                   ORDER BY marker.derived_at_utc DESC, marker.marker_id DESC) = 1)"
            )
        },
    );
    format!(
        "(SELECT * EXCLUDE (rules_rank, newest_rank, newest_at, marked_run) FROM (\
           SELECT *, max(CASE WHEN rules_rank = newest_rank THEN derived_at_utc END) OVER (\
             PARTITION BY from_snapshot_id, to_snapshot_id, substr(successor_pnu, 1, 2)) AS newest_at \
           FROM (SELECT *, max(rules_rank) OVER (PARTITION BY from_snapshot_id, to_snapshot_id, \
             substr(successor_pnu, 1, 2)) AS newest_rank \
           FROM (SELECT lineage.*, latest.run_id AS marked_run, \
                   CASE WHEN coalesce(lineage.evidence_kind, '') = 'steward' THEN NULL \
                   ELSE TRY_CAST(regexp_extract(lineage.rules_version, '^parcel-lineage[.]v([0-9]+)([+].*)?$', 1) AS INTEGER) \
                   END AS rules_rank \
                 FROM {raw} AS lineage LEFT JOIN {latest} AS latest \
                   ON latest.from_snapshot_id = lineage.from_snapshot_id \
                     AND latest.to_snapshot_id = lineage.to_snapshot_id \
                     AND latest.sido = substr(lineage.successor_pnu, 1, 2)))) \
         WHERE coalesce(evidence_kind, '') = 'steward' OR derivation_run_id = marked_run \
           OR (marked_run IS NULL AND rules_rank = newest_rank AND derived_at_utc = newest_at))"
    )
}
/// The catalog name the Spark job's provenance spelled its inputs under; part of the run id.
const PROVENANCE_CATALOG: &str = "lakehouse";

const INPUTS_SQL: &str = include_str!("parcel_lineage_stage/inputs.sql");
const DERIVE_SQL: &str = include_str!("parcel_lineage_stage/derive.sql");
const METHODS_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/parcel-lineage.contract.json");

/// What a link method is (root ADR-0645 2026-12-09 addendum): the `grade` of its links.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MethodKind {
    /// From an official record (공식).
    Official,
    /// By a rule over official records (추정): shown as such, and an official link replaces it.
    Inferred,
}

impl MethodKind {
    /// The kind as the contract and the rows spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Inferred => "inferred",
        }
    }
}

/// The methods `derive.sql` implements, each with the kind it is.
const METHODS: [(&str, MethodKind); 5] = [
    ("code_change_official", MethodKind::Official),
    ("registration_conversion", MethodKind::Official),
    ("jibun_change", MethodKind::Official),
    ("parcel_number_change", MethodKind::Official),
    ("code_change_by_name", MethodKind::Inferred),
];

/// A method in force, as the contract declares it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkMethod {
    /// The `evidence_kind` of its links.
    pub name: String,
    /// The `grade` of its links.
    pub kind: MethodKind,
    /// Part of the rules version: a new one derives again the groups the method reaches.
    pub version: u32,
}

/// The methods `parcel-lineage.contract.json` puts in force, in its order.
///
/// # Errors
/// As [`parse_link_methods`].
pub fn link_methods() -> anyhow::Result<Vec<LinkMethod>> {
    parse_link_methods(
        &serde_json::from_str(METHODS_CONTRACT)
            .context("parcel-lineage.contract.json is not JSON")?,
    )
}

/// The stage of a method line the lineage derives with (root ADR-0646 §2.3).
pub const LINK_STAGE: &str = "link";
/// The stage of a method line that places a source row (`place_link_stage`).
pub const PLACE_STAGE: &str = "place";
/// The stage of a step-1 recipe: how a source's own code becomes a PNU (root ADR-0646 §1.1).
pub const PNU_STAGE: &str = "pnu";

/// The methods a contract's `link_methods` puts in force for the lineage, in its order.
///
/// They are its lines of stage [`LINK_STAGE`]. A line of stage [`PLACE_STAGE`] is the place links'
/// (root ADR-0646 §2.3) and moves neither the lineage nor its rules version.
///
/// # Errors
/// A line of no known stage, a method `derive.sql` does not implement or one declared twice, a kind
/// other than the method's own (an inference declared official would show a guess as an official
/// record), a version that is not positive, or no method at all.
pub fn parse_link_methods(contract: &serde_json::Value) -> anyhow::Result<Vec<LinkMethod>> {
    let listed = contract["link_methods"]
        .as_array()
        .context("link_methods is not a list")?;
    let mut methods: Vec<LinkMethod> = Vec::new();
    for entry in listed {
        let name = entry["method"]
            .as_str()
            .context("a link method without a name")?;
        match entry["stage"].as_str() {
            Some(LINK_STAGE) => {}
            Some(PLACE_STAGE | PNU_STAGE) => continue,
            stage => anyhow::bail!(
                "{name} has no stage {LINK_STAGE}, {PLACE_STAGE} or {PNU_STAGE}: {stage:?}"
            ),
        }
        let kind = method_kind(name)?;
        ensure!(
            entry["kind"].as_str() == Some(kind.as_str()),
            "{name} is {}, not {}",
            kind.as_str(),
            entry["kind"]
        );
        let version = entry["version"]
            .as_u64()
            .filter(|version| *version > 0)
            .and_then(|version| u32::try_from(version).ok())
            .with_context(|| format!("{name} has no positive version"))?;
        ensure!(
            methods.iter().all(|method| method.name != name),
            "{name} is declared twice"
        );
        methods.push(LinkMethod {
            name: name.to_owned(),
            kind,
            version,
        });
    }
    ensure!(!methods.is_empty(), "no link method is in force");
    Ok(methods)
}

fn method_kind(name: &str) -> anyhow::Result<MethodKind> {
    METHODS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, kind)| *kind)
        .with_context(|| format!("{name} is no method derive.sql implements"))
}

/// The rules version of a derivation under `methods`: [`RULES_VERSION`], `+`, each method's version.
///
/// The schedule derives a group with the methods that reach it and again when that list or a version
/// in it changes (`parcel_lineage_schedule::methods_reaching`); the reader takes the newest
/// derivation (`current_lineage`). With no method, [`RULES_VERSION`] alone.
#[must_use]
pub fn rules_version(methods: &[LinkMethod]) -> String {
    if methods.is_empty() {
        return RULES_VERSION.to_owned();
    }
    let listed = methods
        .iter()
        .map(|method| format!("{}.{}", method.name, method.version))
        .collect::<Vec<_>>();
    format!("{RULES_VERSION}+{}", listed.join(","))
}

/// One derivation: a pair of editions and the sido prefixes whose parcels pair with each other.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineageGroup {
    /// `silver.parcel_boundary.source_snapshot_id` of the earlier edition.
    pub from_snapshot_id: String,
    /// The later edition's.
    pub to_snapshot_id: String,
    /// `YYYY-MM-DD` the earlier edition reflects; history before it is already in it.
    pub from_date: String,
    /// `YYYY-MM-DD` the later edition reflects.
    pub to_date: String,
    /// Two-digit sido prefixes of the earlier edition's parcels.
    pub from_sido: Vec<String>,
    /// Two-digit sido prefixes of the later edition's parcels.
    pub to_sido: Vec<String>,
    /// The earliest pair of the editions: its window opens at the start of the history, so a link
    /// dated before the first edition is read too (root ADR-0645 §3).
    pub from_start: bool,
}

/// The Iceberg snapshots a pair's inputs are read at, pinned once per pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct LineagePins {
    /// `silver.parcel_boundary`, for both editions.
    pub boundaries: i64,
    /// `silver.legal_dong_code_change`.
    pub code_changes: i64,
    /// `silver.land_transfer_relation`.
    pub relations: i64,
    /// `silver.parcel_number_change_history`.
    pub number_changes: i64,
}

/// The 동 codes no official pair carries (root ADR-0645 §4(e)).
///
/// Codes that held parcels before and none after, with no pair in the window and no official one
/// before it. Their lots stay unlinked; the run names the codes and counts the lots, and waits for
/// no one.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Unpaired {
    /// Every such code, sorted.
    pub codes: Vec<String>,
    /// Their lots no link names.
    pub lots: u64,
}

/// What one derivation found, for the run's summary and the Slack line.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LineageSummary {
    /// `before − vanished + appeared = after`, and how many changes a link explains.
    pub reconciliation: Reconciliation,
    /// Links per relation.
    pub links_by_relation: std::collections::BTreeMap<String, u64>,
    /// Links per method (their `evidence_kind`).
    pub links_by_method: std::collections::BTreeMap<String, u64>,
    /// What the window's sources said that made no link, per reason (root ADR-0645 §3): a conversion
    /// only one parcel's line states, a claim that is not one to one, a link whose end another link
    /// also reaches (`ambiguous_<relation>`), an inferred link or 동 pair an official one overrules
    /// (`official_overruled_<method>`, `official_overruled_dong_pair`), and the 동 pairs no method in
    /// force reads (`dong_pair_without_method`).
    pub not_linked: std::collections::BTreeMap<String, u64>,
    /// The codes no official pair carries.
    pub unpaired: Unpaired,
}

/// The count reconciliation of one derivation (`parcel_lineage.reconcile`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Reconciliation {
    /// Well-formed parcels of the earlier edition.
    pub before: u64,
    /// Of the later edition.
    pub after: u64,
    /// Parcels whose lot survives, under its own or its paired 동.
    pub kept: u64,
    /// Parcels of the earlier edition that did not survive.
    pub vanished: u64,
    /// Parcels of the later edition no earlier lot reached.
    pub appeared: u64,
    /// Vanished parcels a link names as predecessor.
    pub vanished_explained: u64,
    /// Appeared parcels a link names as successor.
    pub appeared_explained: u64,
    /// Whether the counts balance.
    pub balanced: bool,
}

/// A derived group, staged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedLineage {
    /// The run every row carries: the append's batch identity (the table's load unit is the run).
    pub derivation_run_id: String,
    /// How many rows the derivation made.
    pub rows: u64,
    /// The rows, as one Parquet file; `None` when the derivation made none.
    pub file: Option<StagedFile>,
    /// The rows it made under each sido of the later edition, 0 included: its run marker's counts.
    pub rows_by_sido: std::collections::BTreeMap<String, u64>,
    /// What it found.
    pub summary: LineageSummary,
}

/// The run id of a derivation: the digest of its pins and rules (`rules`, [`rules_version`]).
///
/// The text is the one `parcel_lineage_to_silver.derivation_run_id` hashed (`json.dumps(provenance,
/// sort_keys=True, separators=(",", ":"))`), with the number change history among the Iceberg inputs
/// since rules v2, and the relation lines in place of the history, `from_start` and the methods in
/// force since v3. A run
/// without building-register or ownership inputs, the only kind the schedule ever made, has `null`
/// for them.
///
/// # Errors
/// Refuses a value that is not what the job's parser admitted (a snapshot id, a date, a sido
/// prefix), since anything else would need escaping this does not do.
pub fn derivation_run_id(
    group: &LineageGroup,
    pins: LineagePins,
    rules: &str,
) -> anyhow::Result<String> {
    for text in [
        &group.from_snapshot_id,
        &group.to_snapshot_id,
        &group.from_date,
        &group.to_date,
    ] {
        ensure!(is_plain(text), "{text:?} is not a snapshot id or a date");
    }
    let sido = |prefixes: &[String]| -> anyhow::Result<String> {
        let mut sorted = prefixes.to_vec();
        sorted.sort();
        sorted.dedup();
        ensure!(
            !sorted.is_empty() && sorted.iter().all(|prefix| is_sido(prefix)),
            "sido prefixes must be two digits each: {prefixes:?}"
        );
        Ok(sorted
            .iter()
            .map(|prefix| format!("\"{prefix}\""))
            .collect::<Vec<_>>()
            .join(","))
    };
    let input = |table: &str, snapshot: i64| {
        format!("{{\"snapshot_id\":\"{snapshot}\",\"table\":\"{PROVENANCE_CATALOG}.{table}\"}}")
    };
    let mut key = String::new();
    write!(
        key,
        "{{\"building_source_snapshot_ids\":{{\"from\":null,\"to\":null}},\"from_date\":\"{}\",\"from_sido\":[{}],\
         \"from_snapshot_id\":\"{}\",\"from_start\":{},\"iceberg_inputs\":{{\"boundaries_from\":{},\"boundaries_to\":{},\
         \"code_changes\":{},\"number_changes\":{},\"relations\":{}}},\"ownership_sha256\":{{\"new\":null,\"old\":null}},\
         \"rules_version\":\"{rules}\",\"to_date\":\"{}\",\"to_sido\":[{}],\"to_snapshot_id\":\"{}\"}}",
        group.from_date,
        sido(&group.from_sido)?,
        group.from_snapshot_id,
        group.from_start,
        input("silver.parcel_boundary", pins.boundaries),
        input("silver.parcel_boundary", pins.boundaries),
        input("silver.legal_dong_code_change", pins.code_changes),
        input("silver.parcel_number_change_history", pins.number_changes),
        input(SILVER_LAND_TRANSFER_RELATION.table_name, pins.relations),
        group.to_date,
        sido(&group.to_sido)?,
        group.to_snapshot_id,
    )?;
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    Ok(format!("parcel-lineage-{}", &digest[..24]))
}

pub(crate) fn is_plain(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 200
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

fn is_sido(prefix: &str) -> bool {
    prefix.len() == 2 && prefix.bytes().all(|byte| byte.is_ascii_digit())
}

/// `column`'s rows of the given sido prefixes, as one range per prefix.
///
/// The same rows as `substr(column, 1, 2) IN (…)`, written so the scan can skip a file by the
/// bounds of `column`: read with the function alone, one group read both editions whole.
pub(crate) fn in_sido(column: &str, prefixes: &[String]) -> anyhow::Result<String> {
    let mut sorted = prefixes.to_vec();
    sorted.sort();
    sorted.dedup();
    ensure!(
        !sorted.is_empty() && sorted.iter().all(|prefix| is_sido(prefix)),
        "sido prefixes must be two digits each: {prefixes:?}"
    );
    // ':' sorts right after '9': every value that starts with the prefix and goes on in digits.
    let ranges = sorted
        .iter()
        .map(|prefix| {
            format!(
                "({column} >= '{prefix}' AND {column} < '{prefix}:' AND substr({column}, 1, 2) = '{prefix}')"
            )
        })
        .collect::<Vec<_>>();
    Ok(format!("({})", ranges.join(" OR ")))
}

/// Reads one group's inputs from the lakehouse attached to `stage` as `catalog`.
///
/// # Errors
/// Returns an error when a snapshot cannot be read or a value is not what the job's parser admitted.
pub fn load_inputs(
    stage: &DuckDbParquetStage,
    catalog: &str,
    group: &LineageGroup,
    pins: LineagePins,
) -> anyhow::Result<()> {
    ensure!(
        is_plain(&group.from_snapshot_id) && is_plain(&group.to_snapshot_id),
        "an edition's snapshot id has characters a snapshot id does not use"
    );
    ensure!(
        !catalog.is_empty()
            && catalog
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
        "the catalog must be a plain identifier"
    );
    let connection = stage.connection();
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    let current_relations = relation_rows(
        connection,
        &crate::duckdb_parquet_stage::table_at_in(
            catalog,
            SILVER_LAND_TRANSFER_RELATION.table_name,
            pins.relations,
        )?,
        &in_sido("pnu", &all_sido)?,
    )?;
    let sql = INPUTS_SQL
        .replace(
            "{boundaries_from}",
            &crate::duckdb_parquet_stage::table_at_in(
                catalog,
                "silver.parcel_boundary",
                pins.boundaries,
            )?,
        )
        .replace(
            "{boundaries_to}",
            &crate::duckdb_parquet_stage::table_at_in(
                catalog,
                "silver.parcel_boundary",
                pins.boundaries,
            )?,
        )
        .replace(
            "{code_changes}",
            &crate::duckdb_parquet_stage::table_at_in(
                catalog,
                "silver.legal_dong_code_change",
                pins.code_changes,
            )?,
        )
        .replace("{relations}", &current_relations)
        .replace(
            "{number_changes}",
            &crate::duckdb_parquet_stage::table_at_in(
                catalog,
                "silver.parcel_number_change_history",
                pins.number_changes,
            )?,
        )
        .replace("{from_snapshot_id}", &group.from_snapshot_id)
        .replace("{to_snapshot_id}", &group.to_snapshot_id)
        .replace("{from_sido}", &in_sido("pnu", &group.from_sido)?)
        .replace("{to_sido}", &in_sido("pnu", &group.to_sido)?)
        .replace("{from_old_pnu}", &in_sido("old_pnu", &group.from_sido)?);
    connection
        .execute_batch(&sql)
        .context("DuckDB failed to read the lineage inputs from the lakehouse")
}

/// The columns of the relation lines `derive.sql` reads.
const RELATION_COLUMNS: [&str; 7] = [
    "pnu",
    "transfer_history_seq",
    "relation_kind",
    "related_pnu",
    "parse_status",
    "reason",
    "moved_at",
];

/// The query of the relation lines' current rows in `table` (the table as the load names it at its
/// pin) among `filter` (a predicate on `pnu`), by its contract's `current_row_latest` (root
/// ADR-0645 §2): the newest row per (`pnu`, `transfer_history_seq`), none for a key whose newest row
/// is a removal marker.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
fn relation_rows(connection: &Connection, table: &str, filter: &str) -> anyhow::Result<String> {
    let template = SILVER_LAND_TRANSFER_RELATION
        .current_rows_sql_template()
        .context("the relation lines keep versions per key")?;
    Ok(template
        .replace("{columns}", &RELATION_COLUMNS.join(", "))
        .replace(
            "{source}",
            &crate::duckdb_parquet_stage::with_contract_columns(
                connection,
                &SILVER_LAND_TRANSFER_RELATION,
                table,
            )?,
        )
        .replace("{filter}", filter))
}

/// What the derivation `connection` just ran found.
fn summarize(connection: &duckdb::Connection) -> anyhow::Result<LineageSummary> {
    let count = |sql: &str| -> anyhow::Result<u64> {
        let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(u64::try_from(value)?)
    };
    let counted = |sql: &str| -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
        connection
            .prepare(sql)?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .map(|pair| {
                let (name, count) = pair?;
                Ok((name, u64::try_from(count)?))
            })
            .collect()
    };
    let listed = |sql: &str| -> anyhow::Result<Vec<String>> {
        connection
            .prepare(sql)?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    };
    let (before, after, vanished, appeared) = (
        count("SELECT count(*) FROM before_pnus")?,
        count("SELECT count(*) FROM after_pnus")?,
        count("SELECT count(*) FROM vanished")?,
        count("SELECT count(*) FROM appeared")?,
    );
    Ok(LineageSummary {
        reconciliation: Reconciliation {
            before,
            after,
            kept: before - vanished,
            vanished,
            appeared,
            vanished_explained: count(
                "SELECT count(*) FROM vanished WHERE pnu IN (SELECT predecessor_pnu FROM links)",
            )?,
            appeared_explained: count(
                "SELECT count(*) FROM appeared WHERE pnu IN (SELECT successor_pnu FROM links)",
            )?,
            balanced: before + appeared == after + vanished,
        },
        links_by_relation: counted("SELECT relation, count(*) FROM links GROUP BY relation")?,
        links_by_method: counted("SELECT evidence_kind, count(*) FROM links GROUP BY evidence_kind")?,
        not_linked: counted("SELECT what, n FROM not_linked")?,
        unpaired: Unpaired {
            codes: listed("SELECT code FROM dong_unpaired ORDER BY code")?,
            lots: count(
                "SELECT count(*) FROM vanished WHERE substr(pnu, 1, 10) IN (SELECT code FROM dong_unpaired) \
                 AND pnu NOT IN (SELECT predecessor_pnu FROM links)",
            )?,
        },
    })
}

/// Holds the link methods in force, in their order, as the temp table `link_methods` that
/// `derive.sql` reads; a method whose kind is not its declared one is refused.
fn hold_methods(connection: &duckdb::Connection, methods: &[LinkMethod]) -> anyhow::Result<()> {
    let mut in_force = Vec::with_capacity(methods.len());
    for (order, method) in methods.iter().enumerate() {
        ensure!(
            method_kind(&method.name)? == method.kind,
            "{} is not {}",
            method.name,
            method.kind.as_str()
        );
        in_force.push(format!(
            "('{}', '{}', {})",
            method.name,
            method.kind.as_str(),
            order + 1
        ));
    }
    ensure!(!in_force.is_empty(), "no link method is in force");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE link_methods (method VARCHAR, kind VARCHAR, ord INTEGER); \
             INSERT INTO link_methods VALUES {};",
            in_force.join(", ")
        ))
        .context("DuckDB failed to hold the link methods")
}

/// Derives the group from the inputs `stage` holds with the link `methods` in force, and stages it.
///
/// The inputs are `load_inputs`'s or a test's own tables, the methods [`link_methods`]'s, and each
/// row is stamped `derived_at` (whole seconds).
///
/// # Errors
/// An error when a date is not `YYYY-MM-DD`, one side holds no parcel, a method is not one
/// `derive.sql` implements as its kind, or `DuckDB` fails. A 동 code no pair carries is no error:
/// the summary names it ([`Unpaired`]).
pub fn stage_group(
    stage: &DuckDbParquetStage,
    shape: &TableShape,
    group: &LineageGroup,
    pins: LineagePins,
    methods: &[LinkMethod],
    derived_at: DateTime<Utc>,
) -> anyhow::Result<StagedLineage> {
    for date in [&group.from_date, &group.to_date] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .with_context(|| format!("{date:?} must be YYYY-MM-DD"))?;
    }
    ensure!(
        group.from_date < group.to_date,
        "the earlier edition's date must be before the later one's"
    );
    let rules = rules_version(methods);
    let derivation_run_id = derivation_run_id(group, pins, &rules)?;
    let connection = stage.connection();
    let count = |sql: &str| -> anyhow::Result<u64> {
        let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(u64::try_from(value)?)
    };
    let (before_raw, after_raw) = (
        count("SELECT count(*) FROM before_raw")?,
        count("SELECT count(*) FROM after_raw")?,
    );
    ensure!(
        before_raw > 0 && after_raw > 0,
        "no parcels for one side: before={before_raw} after={after_raw}"
    );
    let sql = DERIVE_SQL
        .replace("{from_date}", &group.from_date)
        .replace("{to_date}", &group.to_date)
        .replace("{from_day}", &group.from_date.replace('-', ""))
        .replace("{to_day}", &group.to_date.replace('-', ""))
        .replace(
            "{from_start}",
            if group.from_start { "TRUE" } else { "FALSE" },
        );
    hold_methods(connection, methods)?;
    connection
        .execute_batch(crate::legal_dong_code_change_stage::PAIR_ROWS_SQL)
        .context("DuckDB failed to read the code change pairs in force")?;
    connection
        .execute_batch(&sql)
        .context("DuckDB failed to derive the lineage")?;
    let summary = summarize(connection)?;
    let rows = count("SELECT count(*) FROM lineage_rows")?;
    let rows_by_sido = group
        .to_sido
        .iter()
        .map(|sido| {
            ensure!(is_sido(sido), "{sido:?} is not a sido prefix");
            Ok((
                sido.clone(),
                count(&format!(
                    "SELECT count(*) FROM lineage_rows WHERE substr(successor_pnu, 1, 2) = '{sido}'"
                ))?,
            ))
        })
        .collect::<anyhow::Result<std::collections::BTreeMap<_, _>>>()?;
    let file = if rows == 0 {
        None
    } else {
        ensure!(
            is_plain(&derivation_run_id),
            "the run id is not a plain name"
        );
        let query = format!(
            "SELECT predecessor_pnu, successor_pnu, relation, cardinality, effective_date, grade, evidence_kind, \
             evidence_ref, '{}' AS from_snapshot_id, '{}' AS to_snapshot_id, '{rules}' AS rules_version, \
             '{derivation_run_id}' AS derivation_run_id, to_timestamp({}) AS derived_at_utc \
             FROM lineage_rows ORDER BY successor_pnu",
            group.from_snapshot_id,
            group.to_snapshot_id,
            derived_at.timestamp()
        );
        Some(stage.write(shape, &query, &derivation_run_id)?)
    };
    Ok(StagedLineage {
        derivation_run_id,
        rows,
        file,
        rows_by_sido,
        summary,
    })
}

/// The run marker of one derivation of the group, as the query its rows are staged from, and the
/// marker's identity.
///
/// One row per sido of the later edition with the rows the run made there (`rows_by_sido`, 0
/// included), appended to [`LINEAGE_RUN_TABLE`] after the rows: the readers of a bundle read the
/// run of its latest marker (`current_lineage`), so a run that made no link leaves the bundle with
/// none (root ADR-0645, 2026-12-09 addendum). The identity is the run id and the moment, so a run
/// chosen again later (a method turned off, then on) marks again.
///
/// # Errors
/// Refuses a value that is not what the job's parser admitted, or a sido of the group with no count.
pub fn run_markers(
    group: &LineageGroup,
    derivation_run_id: &str,
    rules: &str,
    derived_at: DateTime<Utc>,
    rows_by_sido: &std::collections::BTreeMap<String, u64>,
) -> anyhow::Result<(String, String)> {
    ensure!(
        is_plain(&group.from_snapshot_id)
            && is_plain(&group.to_snapshot_id)
            && is_plain(derivation_run_id),
        "a snapshot id or the run id has characters it does not use"
    );
    ensure!(
        rules.starts_with(RULES_VERSION)
            && rules.bytes().all(|byte| byte.is_ascii_alphanumeric()
                || matches!(byte, b'.' | b'_' | b'-' | b'+' | b',')),
        "{rules:?} is not a rules version"
    );
    let at = derived_at.timestamp();
    let marker_id = format!("{derivation_run_id}-{at}");
    let values = group
        .to_sido
        .iter()
        .map(|sido| {
            ensure!(is_sido(sido), "{sido:?} is not a sido prefix");
            let rows = rows_by_sido
                .get(sido)
                .with_context(|| format!("no count for sido {sido}"))?;
            Ok(format!("('{sido}', {rows})"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !values.is_empty(),
        "the group names no sido of the later edition"
    );
    let query = format!(
        "SELECT '{}' AS from_snapshot_id, '{}' AS to_snapshot_id, sido, '{rules}' AS rules_version, \
         '{derivation_run_id}' AS derivation_run_id, CAST(row_count AS BIGINT) AS row_count, \
         to_timestamp({at}) AS derived_at_utc, '{marker_id}' AS marker_id \
         FROM (VALUES {}) AS marker(sido, row_count)",
        group.from_snapshot_id,
        group.to_snapshot_id,
        values.join(", ")
    );
    Ok((marker_id, query))
}

#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod tests;
