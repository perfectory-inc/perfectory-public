//! The write path of a Gold of appended row versions: plan from the newest commit
//! that records `foundation.version-seq`, diff the recomputed keys against the head's current rows,
//! check, append only the keys that changed (a removal marker for a key that left) while `main` is
//! still the head the diff read, and pin what the next run plans from.
//!
//! The table's producer computes its rows into a `DuckDB` table (`built`: the replaced table's
//! columns, one row per key) for the keys it recomputed; everything after that is here, so every
//! versions table is written the same way. No Spark session.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, HeadMoved, LakehouseDataCommitter, RowAccount, StagedFile, Unit,
};
use foundation_publisher_core::{acceptance_gates, pipes};
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    with_contract_columns, DuckDbParquetStage, STAGED_FILE_BYTES,
};
use foundation_publisher_silver::kind_versions_stage::AppendedColumns;
use foundation_publisher_silver::row_account_count::rows_by_group;
use lakehouse_domain::{LakehouseError, LakehouseTableContract, GOLD_VERSIONS_PNU_PARTITION};
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod appended;
pub(crate) use appended::appended_sql;
mod together;
/// The table's commit number and its 시도 states: one part with their readers.
pub(crate) use foundation_publisher_core::partition_states::{
    BuiltFrom, PartitionStates, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY,
};
pub(crate) use together::{append_together, TogetherAppend};
/// The current rows after the commit.
pub(crate) const CURRENT_RECORDS_PROPERTY: &str = "foundation.current-records";
/// The input pins, as `gold_rebuild.pins_property_value` writes them.
pub(crate) const SOURCE_SNAPSHOTS_PROPERTY: &str = "foundation.source-iceberg-snapshots";
/// The current tables the build read beside its inputs ([`current_pins`]), as [`pins_property`]
/// writes them: a partial run reads its base side there.
pub(crate) const CURRENT_SNAPSHOTS_PROPERTY: &str = "foundation.current-snapshots";
/// The producer's code version (`gold_code_version.PROPERTY`).
pub(crate) const CODE_VERSION_PROPERTY: &str = "foundation.build-source-sha256";
/// Where a lane's run gives its code version (`collect_lane.CODE_VERSION_ENV`).
pub(crate) const CODE_VERSION_ENV: &str = foundation_shared_kernel::settings::names::CODE_VERSION;

/// The code version this run builds under and records: its Dagster asset's.
///
/// The lane gives it; the binary never computes one. A build of another version than the head
/// records builds whole and appends only the keys whose rows differ.
///
/// # Errors
/// Returns an error when the run was given no code version.
pub(crate) fn code_version() -> anyhow::Result<String> {
    Ok(foundation_shared_kernel::settings::required(
        CODE_VERSION_ENV,
    )?)
}
/// The served parcel edition the rows were built from (`gold_rebuild.SERVED_EDITION_PROPERTY`).
pub(crate) const SERVED_EDITION_PROPERTY: &str = "foundation.served-parcel-edition";
/// The current rows' fingerprint (`gold_fingerprint.PROPERTY`).
pub(crate) const FINGERPRINT_PROPERTY: &str = "foundation.content-fingerprint";
/// The keys this commit appended (`gold_incremental.KEYS_CHANGED_PROPERTY`).
pub(crate) const KEYS_CHANGED_PROPERTY: &str =
    foundation_publisher_core::lakehouse_data_commit::KEYS_CHANGED_PROPERTY;
/// Whether a commit's keys were found by building every PNU (`full`: a first build, a moved code
/// version, edition or whole-table input) or only the PNUs whose inputs changed (`partial`, a
/// parcel boundary fold). A reader that must start from a whole build, as a tile bake's input
/// version does, finds it here.
pub(crate) const BUILD_SCOPE_PROPERTY: &str = "foundation.build-scope";

/// The [`BUILD_SCOPE_PROPERTY`] of a commit built from every PNU (`whole`) or from the changed ones.
pub(crate) const fn build_scope(whole: bool) -> &'static str {
    if whole {
        "full"
    } else {
        "partial"
    }
}
/// The tag on the commit the next run plans from (`gold_incremental.BUILD_TAG`).
pub(crate) const BUILD_TAG: &str = "foundation-gold-build";
/// The tag that keeps, on each input, the snapshot the table was last built from
/// (`gold_incremental.INPUT_TAG_PREFIX`).
pub(crate) const INPUT_TAG_PREFIX: &str = "foundation-gold-input-";
/// `gold_fingerprint.HEX_DIGITS`.
const FINGERPRINT_HEX_DIGITS: usize = 15;

/// The commit the next run plans from: the newest in `main`'s ancestry that records the version
/// sequence; only compactions follow it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Base {
    /// Its snapshot.
    pub snapshot_id: i64,
    /// Its `foundation.version-seq`.
    pub version_seq: i64,
    /// The input pins it records.
    pub pins: BTreeMap<String, i64>,
    /// The current tables it read beside them ([`CURRENT_SNAPSHOTS_PROPERTY`]); none recorded
    /// in earlier commits.
    pub currents: BTreeMap<String, i64>,
    /// Its code version.
    pub code_version: String,
    /// The served parcel edition it was built from, if it records one.
    pub served_edition: Option<String>,
    /// The current rows after it.
    pub current_records: u64,
    /// The fingerprint of the current rows after it: (rows, digest sum).
    pub fingerprint: (u64, u128),
}

/// `rows:<count>;digest_sum:<sum>`.
fn parse_fingerprint(text: &str) -> anyhow::Result<(u64, u128)> {
    let (rows, sum) = text
        .strip_prefix("rows:")
        .and_then(|rest| rest.split_once(";digest_sum:"))
        .with_context(|| format!("{text:?} is not a content fingerprint"))?;
    Ok((rows.parse()?, sum.parse()?))
}

pub(crate) fn fingerprint_text((rows, sum): (u64, u128)) -> String {
    format!("rows:{rows};digest_sum:{sum}")
}

/// The base of `history` (`main`'s lineage, newest first), or `None` for a table with no row yet.
///
/// # Errors
/// Refuses a table that holds rows and no commit that records the version sequence: its order
/// would start again at 1.
pub(crate) fn base(history: &[IcebergSnapshotSummary]) -> anyhow::Result<Option<Base>> {
    for snapshot in history {
        let Some(sequence) = snapshot.summary.get(VERSION_SEQ_PROPERTY) else {
            continue;
        };
        let summary = &snapshot.summary;
        let required = |key: &str| {
            summary.get(key).with_context(|| {
                format!(
                    "snapshot {} records {VERSION_SEQ_PROPERTY} and no {key}",
                    snapshot.snapshot_id
                )
            })
        };
        return Ok(Some(Base {
            snapshot_id: snapshot.snapshot_id,
            version_seq: sequence
                .parse()
                .context("foundation.version-seq is not a number")?,
            pins: snapshot.source_snapshots(),
            currents: summary
                .get(CURRENT_SNAPSHOTS_PROPERTY)
                .map_or_else(|| Ok(BTreeMap::new()), |text| parse_pins(text))?,
            code_version: required(CODE_VERSION_PROPERTY)?.clone(),
            served_edition: summary.get(SERVED_EDITION_PROPERTY).cloned(),
            current_records: required(CURRENT_RECORDS_PROPERTY)?.parse()?,
            fingerprint: parse_fingerprint(required(FINGERPRINT_PROPERTY)?)?,
        }));
    }
    let rows = history
        .first()
        .and_then(|head| head.summary.get("total-records"))
        .map_or(Ok(0), |text| text.parse::<u64>())?;
    ensure!(
        rows == 0,
        "the table holds {rows} rows and no commit in main's ancestry records {VERSION_SEQ_PROPERTY}: \
         its version order cannot be continued"
    );
    Ok(None)
}

/// The run's identity: the table, its inputs, the code and the edition. A rerun of the same build
/// names the same batch, so the append's re-run guard refuses a second copy.
pub(crate) fn run_id(
    table: lakehouse_domain::TableName,
    pins: &BTreeMap<String, i64>,
    code_version: &str,
    served_edition: &str,
) -> String {
    let mut hash = Sha256::new();
    hash.update(table.as_bytes());
    hash.update([0]);
    for (input, snapshot) in pins {
        hash.update(format!("{input}={snapshot};").as_bytes());
    }
    hash.update([0]);
    hash.update(code_version.as_bytes());
    hash.update([0]);
    hash.update(served_edition.as_bytes());
    let digest = format!("{:x}", hash.finalize());
    format!("{}-{}", table.replace('.', "-"), &digest[..40])
}

/// The version a 시도 is built at: what the build reads. Two builds at one version write the same
/// rows.
pub(crate) fn data_version(from: &BuiltFrom) -> String {
    let mut hash = Sha256::new();
    for (input, snapshot) in &from.pins {
        hash.update(format!("{input}={snapshot};").as_bytes());
    }
    hash.update([0]);
    hash.update(from.code_version.as_bytes());
    hash.update([0]);
    hash.update(from.served_edition.as_bytes());
    // The last separator is part of every version the tables' commits hold.
    hash.update([0]);
    let digest = format!("{:x}", hash.finalize());
    digest[..32].to_owned()
}

/// The pins as the summary property holds them: a JSON object of table to snapshot id text,
/// sorted, without spaces (`gold_rebuild.pins_property_value`).
pub(crate) fn pins_property(pins: &BTreeMap<String, i64>) -> anyhow::Result<String> {
    Ok(serde_json::to_string(
        &pins
            .iter()
            .map(|(table, snapshot)| (table.clone(), snapshot.to_string()))
            .collect::<BTreeMap<_, _>>(),
    )?)
}

/// [`pins_property`]'s text read back.
fn parse_pins(text: &str) -> anyhow::Result<BTreeMap<String, i64>> {
    serde_json::from_str::<BTreeMap<String, String>>(text)
        .with_context(|| format!("{text:?} is not a pins property"))?
        .into_iter()
        .map(|(table, snapshot)| Ok((table, snapshot.parse()?)))
        .collect()
}

/// What one commit appends: the diff of `built` against the head's current rows.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub(crate) struct Diff {
    /// Keys `built` holds.
    pub built: u64,
    /// Keys new to the table.
    pub added: u64,
    /// Keys whose content changed.
    pub changed: u64,
    /// Keys the recomputed range no longer holds (a removal marker each).
    pub removed: u64,
    /// The head's current rows in the recomputed range.
    pub current_in_range: u64,
    /// Per group of the table's rows check: [keys `built` holds, the head's current rows in the
    /// range], the run's row account ([`Diff::account`]).
    pub by_group: BTreeMap<String, [u64; 2]>,
}

impl std::ops::AddAssign for Diff {
    fn add_assign(&mut self, other: Self) {
        self.built += other.built;
        self.added += other.added;
        self.changed += other.changed;
        self.removed += other.removed;
        self.current_in_range += other.current_in_range;
        for (group, [built, current]) in other.by_group {
            let held = self.by_group.entry(group).or_default();
            held[0] += built;
            held[1] += current;
        }
    }
}

impl Diff {
    /// What became of the keys the run built: each one read,
    /// standing in for the head's current rows of the ranges it recomputed. A key `built` holds
    /// once (`diff` refuses another), so none is dropped here.
    pub(crate) fn account(&self, versions: &LakehouseTableContract) -> RowAccount {
        let mut account = RowAccount::changing_of(Unit::Keys, versions);
        for (group, [built, current]) in &self.by_group {
            account.read(group, *built).replaced(group, *current);
        }
        account
    }

    pub(crate) const fn keys(&self) -> u64 {
        self.added + self.changed + self.removed
    }
}

/// What a diff holds of changed keys under a renumbered 동·리 code.
///
/// The provider re-issues every row of a renumbered code with its new release's dates (광주·전남 on
/// 2026-10-25: every re-keyed ownership key changed its dates, 94-96% nothing else), so each such
/// key's document changes though its content may not. A key whose document differs only in the
/// fields its kind declares a renumbering re-issues ([`KindVersionsStage::renumbering_reissues`]),
/// and in no other content column, does not count against the bound on changed keys; any other
/// difference does, as on every other key.
///
/// [`KindVersionsStage::renumbering_reissues`]: foundation_publisher_silver::kind_versions_stage::KindVersionsStage::renumbering_reissues
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub(crate) struct Renumbered {
    /// Changed keys under a renumbered code.
    pub changed: u64,
    /// Of them, those whose document differs only in the re-issued fields.
    pub reissued: u64,
    /// For each document field (`<section>.<field>`) and each other content column, how many of
    /// `changed` differ in it: the gate's evidence.
    pub columns: BTreeMap<String, u64>,
}

impl std::ops::AddAssign for Renumbered {
    fn add_assign(&mut self, other: Self) {
        self.changed += other.changed;
        self.reissued += other.reissued;
        for (column, count) in other.columns {
            *self.columns.entry(column).or_default() += count;
        }
    }
}

/// The served codes the new side's renumbering translated into ([`renumbered`] reads them).
const RENUMBERED_CODES: &str = "renumbered_codes";

/// Keeps the served codes the new side's `renumbering` translated into.
///
/// Before a base spool replaces that table with the base's.
///
/// # Errors
/// Returns an error when `DuckDB` refuses the statement: the spool left no `renumbering`.
pub(crate) fn keep_renumbered_codes(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {RENUMBERED_CODES} AS SELECT DISTINCT dst AS code FROM renumbering;"
    ))?;
    Ok(())
}

/// What the range [`diff`] last left holds of changed keys a renumbering touched: those under a
/// renumbered code, or of a table kept per place the places that show another number than before.
///
/// Read from `appended` and `current_rows`, when the kind declares the fields a renumbering
/// re-issues of its `section` document (`reissued`); `None` when it declares none.
///
/// # Errors
/// Refuses a declaration on a table not keyed by the parcel alone and a name that is no plain
/// identifier; returns an error when `DuckDB` refuses a statement.
pub(crate) fn renumbered(
    connection: &Connection,
    commit: &Commit<'_>,
    section: &str,
    reissued: &[&str],
) -> anyhow::Result<Option<Renumbered>> {
    if reissued.is_empty() {
        return Ok(None);
    }
    let (key, touched) = match commit.key()? {
        ["place_id"] => ("place_id", "a.pnu <> c.pnu".to_owned()),
        ["pnu"] => (
            "pnu",
            format!("substr(a.pnu, 1, 10) IN (SELECT code FROM {RENUMBERED_CODES})"),
        ),
        other => anyhow::bail!(
            "{} declares the fields a renumbering re-issues, but a renumbering moves a parcel's number and its key is \
             {other:?}, not the parcel alone",
            commit.table
        ),
    };
    let plain = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    };
    ensure!(
        plain(section) && reissued.iter().all(|field| plain(field)),
        "the document {section:?} or a re-issued field of {reissued:?} is no plain name"
    );
    let others = commit
        .content_columns
        .iter()
        .filter(|column| {
            !["pnu", "row_digest", section].contains(*column)
                && !PER_COMMIT_STAMPS.contains(*column)
        })
        .map(|column| {
            format!("CASE WHEN a.{column} IS DISTINCT FROM c.{column} THEN '{column}' END")
        })
        .collect::<Vec<_>>();
    let other_columns = if others.is_empty() {
        "CAST([] AS VARCHAR[])".to_owned()
    } else {
        format!(
            "list_filter([{}], lambda name: name IS NOT NULL)",
            others.join(", ")
        )
    };
    // RFC 7386: a field the patch sets to null is left out.
    let patch = format!(
        "'{{{}}}'::JSON",
        reissued
            .iter()
            .map(|field| format!("\"{field}\":null"))
            .collect::<Vec<_>>()
            .join(",")
    );
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE renumbered_changes AS \
         SELECT CAST(c.{section} AS JSON) AS old_document, CAST(a.{section} AS JSON) AS new_document, \
                {other_columns} AS other_columns \
         FROM appended a JOIN current_rows c USING ({key}) \
         WHERE a.change = 'changed' AND {touched};"
    ))?;
    let (changed, only_reissued): (i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE len(other_columns) = 0 \
               AND json_merge_patch(old_document, {patch}) = json_merge_patch(new_document, {patch})) \
             FROM renumbered_changes"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let columns = connection
        .prepare(&format!(
            "SELECT name, count(*) FROM ( \
               SELECT '{section}.' || field AS name \
               FROM renumbered_changes, \
                 unnest(list_distinct(list_concat(json_keys(old_document), json_keys(new_document)))) AS fields(field) \
               WHERE json_extract(old_document, '$.\"' || field || '\"') \
                 IS DISTINCT FROM json_extract(new_document, '$.\"' || field || '\"') \
               UNION ALL SELECT unnest(other_columns) AS name FROM renumbered_changes) \
             GROUP BY name ORDER BY name"
        ))?
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .map(|row| {
            let (name, count) = row?;
            Ok((name, u64::try_from(count)?))
        })
        .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
    Ok(Some(Renumbered {
        changed: u64::try_from(changed)?,
        reissued: u64::try_from(only_reissued)?,
        columns,
    }))
}

/// A document's reference periods: the date a value is of, as each provider's field spells it, wherever the
/// document holds it (`@document@` is the document). The ownership's `base_year_month` is not read: a new release of
/// it moves few of the parcels, so its share stays under the limit without it.
const REFERENCE_PERIODS: [&str; 2] = [
    "json_extract_string(@document@, '$..base_date')",
    "list_transform(list_zip(json_extract_string(@document@, '$..base_year'), \
       json_extract_string(@document@, '$..base_month')), lambda pair: pair[1] || lpad(pair[2], 2, '0'))",
];

/// Of the changed keys the range [`diff`] last left, those whose document's newest reference period is later than the
/// document it replaces had ([`REFERENCE_PERIODS`]), and which holds no fewer periods than that one.
///
/// A price published once a year adds its date to every document of a 시도 in one commit: the source moved on, and the
/// share of the keys that changed says nothing of a defect. A document that had no period, or keeps its own, is not one;
/// nor is one whose history shrank as the new date came. The document's columns are counted together, so that a value
/// that moves from one to another is no loss.
///
/// # Errors
/// Returns an error when `DuckDB` refuses the statement.
pub(crate) fn advanced(connection: &Connection, commit: &Commit<'_>) -> anyhow::Result<u64> {
    let periods: Vec<String> = commit
        .content_columns
        .iter()
        .filter(|column| column.ends_with("_json"))
        .flat_map(|column| {
            REFERENCE_PERIODS.map(|period| period.replace("@document@", &format!("{column}::JSON")))
        })
        .collect();
    if periods.is_empty() {
        return Ok(0);
    }
    let key = commit.key()?.join(", ");
    let of = |side: &str| {
        let named = periods.iter().enumerate();
        named
            .map(|(at, period)| {
                format!(
                    "list_max({period}) AS {side}_{at}, coalesce(len({period}), 0) AS {side}_held_{at}"
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let later = (0..periods.len())
        .map(|at| format!("coalesce(new_{at} > old_{at}, FALSE)"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let held = |side: &str, field: usize| {
        (field..periods.len())
            .step_by(REFERENCE_PERIODS.len())
            .map(|at| format!("{side}_held_{at}"))
            .collect::<Vec<_>>()
            .join(" + ")
    };
    let kept = (0..REFERENCE_PERIODS.len())
        .map(|field| format!("{} >= {}", held("new", field), held("old", field)))
        .collect::<Vec<_>>()
        .join(" AND ");
    // Each side is cut to its periods before the join: the documents of a 시도 are not held side by side.
    let count: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM (SELECT {key}, {new} FROM appended WHERE change = 'changed') \
             JOIN (SELECT {key}, {old} FROM current_rows \
                   SEMI JOIN (SELECT {key} FROM appended WHERE change = 'changed') USING ({key})) \
             USING ({key}) WHERE ({later}) AND {kept}",
            new = of("new"),
            old = of("old"),
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(count)?)
}

/// How a run's rows reach the table.
pub(crate) struct Commit<'a> {
    pub table: lakehouse_domain::TableName,
    pub versions: &'a LakehouseTableContract,
    /// The replaced table's columns: what `built` holds, in the table's order.
    pub content_columns: Vec<&'static str>,
    /// `main`'s head the diff reads (`None`: the table has no snapshot).
    pub head: Option<i64>,
    pub base: Option<Base>,
    pub version_seq: i64,
    /// The stamps a removal marker carries (this commit's).
    pub source_snapshot_id: String,
    pub published_at_utc: String,
    /// The columns worked out only for the rows it appends.
    pub appended_columns: Option<AppendedColumns>,
}

/// The columns each build stamps on the rows it writes: the replaced table's per-commit partition
/// and the run's start (`appended_sql` stamps both on a removal marker). They differ on every commit
/// and say nothing of the content, so neither a digest nor a takeover verdict reads them.
pub(crate) const PER_COMMIT_STAMPS: [&str; 2] = ["source_snapshot_id", "published_at_utc"];

impl Commit<'_> {
    /// The key: the versions table's current-row key (`pnu` for a by-PNU table).
    ///
    /// # Errors
    /// The versions table keeps no versions per key.
    pub(crate) fn key(&self) -> anyhow::Result<&'static [&'static str]> {
        Ok(self
            .versions
            .current_row_latest()
            .context("the versions table has no current-row rule")?
            .key)
    }
}

/// Diffs `built` against the current rows of the head among the keys `range` keeps (a predicate
/// on the key columns) and leaves the rows to append in `appended`.
///
/// # Errors
/// Refuses two current rows of one key at the head (the SQL rule keeps ties; the write path must
/// not) and a key `built` holds twice.
pub(crate) fn diff(
    connection: &Connection,
    commit: &Commit<'_>,
    range: &str,
) -> anyhow::Result<Diff> {
    let key = commit.key()?.join(", ");
    let content = commit.content_columns.join(", ");
    let current = match commit.head {
        Some(head) => commit
            .versions
            .current_row_latest()
            .context("the versions table has no current-row rule")?
            .current_rows_sql(
                &with_contract_columns(
                    connection,
                    commit.versions,
                    &foundation_publisher_silver::duckdb_parquet_stage::table_at(
                        commit.table.as_str(),
                        lakehouse_infrastructure::SnapshotPin::head(head),
                    )?,
                )?,
                &commit.content_columns,
                range,
            ),
        None => format!("SELECT {content} FROM built WHERE FALSE"),
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE current_rows AS {current};"
    ))?;
    let count = |sql: &str| -> anyhow::Result<u64> {
        let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(u64::try_from(value)?)
    };
    let (rows, keys) = (
        count("SELECT count(*) FROM current_rows")?,
        count(&format!("SELECT count(DISTINCT ({key})) FROM current_rows"))?,
    );
    ensure!(
        rows == keys,
        "the head holds {} current rows tied on version_seq",
        rows - keys
    );
    let (built, built_keys) = (
        count("SELECT count(*) FROM built")?,
        count(&format!("SELECT count(DISTINCT ({key})) FROM built"))?,
    );
    ensure!(
        built == built_keys,
        "the build holds {} keys more than once",
        built - built_keys
    );
    assert_coverage(connection, commit)?;
    connection.execute_batch(&appended_sql(commit)?)?;
    let grouping = RowAccount::changing_of(Unit::Keys, commit.versions);
    let built_by_group = rows_by_group(connection, "built", &grouping)?;
    let mut by_group: BTreeMap<String, [u64; 2]> = built_by_group
        .into_iter()
        .map(|(group, keys)| (group, [keys, 0]))
        .collect();
    for (group, rows) in rows_by_group(connection, "current_rows", &grouping)? {
        by_group.entry(group).or_default()[1] = rows;
    }
    Ok(Diff {
        by_group,
        built,
        added: count("SELECT count(*) FROM appended WHERE change = 'added'")?,
        changed: count("SELECT count(*) FROM appended WHERE change = 'changed'")?,
        removed: count("SELECT count(*) FROM appended WHERE change = 'removed'")?,
        current_in_range: rows,
    })
}

/// The acceptance gate (`acceptance-gates.contract.json`), the one
/// bound for every table that carries served sections.
pub(crate) const COVERAGE_GATE: &str = "served_section_coverage";
/// A section column holding one of these is empty (`section_coverage.EMPTY_VALUES`).
const EMPTY_SECTION_VALUES: &str = "'[]', '{}', 'null', ''";
/// The whole range, beside its 시도.
const WHOLE: &str = "all";

/// The coverage bound: the share a section's PNU count may fall by, and how many standard
/// deviations of a region's own count are noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CoverageBound {
    pub max_drop_fraction: f64,
    pub noise_sigmas: f64,
}

fn coverage_bound() -> anyhow::Result<CoverageBound> {
    Ok(CoverageBound {
        max_drop_fraction: acceptance_gates::threshold(COVERAGE_GATE, "section_share_drop")?.value,
        // One count of noise for every gate: the parcel resolution gate's.
        noise_sigmas: acceptance_gates::argument("parcel_source_resolution", "noise_sigmas")?,
    })
}

/// (section, 시도) -> PNUs whose section is non-empty.
pub(crate) type Coverage = BTreeMap<(String, String), u64>;

/// The region `region` is compared as, following `parent` to its root.
fn root_of(parent: &BTreeMap<String, String>, region: &str) -> String {
    let mut region = region.to_owned();
    while let Some(up) = parent.get(&region).filter(|up| **up != region) {
        region.clone_from(up);
    }
    region
}

/// Region -> the region it is compared as (`section_coverage.merged_regions`): a recorded 시도 pair
/// whose old side only the served rows hold and whose new side the build holds (or the reverse)
/// joins the two, so moving PNUs to a new code is not a loss; every other region is itself.
fn merged_regions(
    served: &BTreeSet<String>,
    built: &BTreeSet<String>,
    pairs: &[(String, String)],
) -> BTreeMap<String, String> {
    let mut parent: BTreeMap<String, String> = served
        .union(built)
        .map(|region| (region.clone(), region.clone()))
        .collect();
    let only_served = |region: &String| served.contains(region) && !built.contains(region);
    for (old, new) in pairs {
        if old == new || !parent.contains_key(old) || !parent.contains_key(new) {
            continue;
        }
        if (only_served(old) && built.contains(new)) || (only_served(new) && built.contains(old)) {
            let (old_root, new_root) = (root_of(&parent, old), root_of(&parent, new));
            parent.insert(old_root, new_root);
        }
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for region in parent.keys() {
        groups
            .entry(root_of(&parent, region))
            .or_default()
            .push(region.clone());
    }
    parent
        .keys()
        .map(|region| {
            let group = groups
                .get(&root_of(&parent, region))
                .map_or_else(|| region.clone(), |group| group.join("+"));
            (region.clone(), group)
        })
        .collect()
}

fn regrouped(coverage: &Coverage, regions: &BTreeMap<String, String>) -> Coverage {
    let mut out = Coverage::new();
    for ((section, region), present) in coverage {
        let grouped = regions.get(region).unwrap_or(region).clone();
        for slot in [grouped, WHOLE.to_owned()] {
            *out.entry((section.clone(), slot)).or_default() += present;
        }
    }
    out
}

/// Every (section, region) whose PNU count fell by more than the bound, as readable lines
/// (`section_coverage.breaches` of a kind table, whose rows are its PNUs).
pub(crate) fn coverage_breaches(
    served: &Coverage,
    built: &Coverage,
    pairs: &[(String, String)],
    bound: CoverageBound,
) -> Vec<String> {
    let regions_of =
        |coverage: &Coverage| coverage.keys().map(|(_, region)| region.clone()).collect();
    let regions = merged_regions(&regions_of(served), &regions_of(built), pairs);
    let (before, after) = (regrouped(served, &regions), regrouped(built, &regions));
    let mut found = Vec::new();
    for ((section, region), present) in &before {
        let now = after
            .get(&(section.clone(), region.clone()))
            .copied()
            .unwrap_or(0);
        // PNU counts are far below 2^52, so the floats are exact.
        #[allow(clippy::cast_precision_loss)]
        let (present_f, now_f) = (*present as f64, now as f64);
        // A region's count moves by chance about its square root, so a small region (or a partial
        // run of a few PNUs) is held to that noise and a large one to the share.
        let allowed =
            (present_f * bound.max_drop_fraction).max(bound.noise_sigmas * present_f.sqrt());
        if present_f - now_f > allowed {
            let place = if region == WHOLE {
                "the whole recomputed range".to_owned()
            } else {
                format!("시도 {region}")
            };
            found.push(format!("{section} in {place}: {present} -> {now} PNUs"));
        }
    }
    found
}

/// (section, 시도) counts of `relation`'s rows whose section column is non-empty, by the 시도 `unit` begins with.
fn coverage_of(
    connection: &Connection,
    relation: &str,
    unit: &str,
    sections: &[&str],
) -> anyhow::Result<Coverage> {
    let mut coverage = Coverage::new();
    for section in sections {
        let mut statement = connection.prepare(&format!(
            "SELECT substr({unit}, 1, 2), count(*) FROM {relation} \
             WHERE coalesce({section}, '') NOT IN ({EMPTY_SECTION_VALUES}) GROUP BY 1"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (region, present) = row?;
            coverage.insert(((*section).to_owned(), region), u64::try_from(present)?);
        }
    }
    Ok(coverage)
}

/// The 시도 pairs (old 시도, new 시도) of the code change table, when the stage read it: every
/// `DuckDB` stage that reads `silver.legal_dong_code_change` leaves its pairs in `pair_rows`
/// (`legal_dong_code_change_stage`); a stage that does not has none.
fn region_pairs(connection: &Connection) -> anyhow::Result<Vec<(String, String)>> {
    let present: i64 = connection.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE table_name = 'pair_rows'",
        [],
        |row| row.get(0),
    )?;
    if present == 0 {
        return Ok(Vec::new());
    }
    let mut statement = connection.prepare(
        "SELECT DISTINCT substr(old_code, 1, 2), substr(new_code, 1, 2) FROM pair_rows \
         WHERE substr(old_code, 1, 2) <> substr(new_code, 1, 2) ORDER BY 1, 2",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Refuses, before anything is appended, a build whose served sections lost a 시도's coverage
/// against the head's current rows over the same recomputed range: on 2026-10-16 a
/// panel lost one 시도's section with every row still present. The sections are the content
/// columns that hold documents (`*_json`); a 시도 outside the range is unchanged by this commit.
/// The verdict is reported as the table's check of the gate (`pipes::gate_verdict`).
fn assert_coverage(connection: &Connection, commit: &Commit<'_>) -> anyhow::Result<()> {
    let sections: Vec<&str> = commit
        .content_columns
        .iter()
        .copied()
        .filter(|column| column.ends_with("_json"))
        .collect();
    // The sections are a parcel's: a table whose key starts with neither its place nor its PNU serves no
    // parcel a section. A table whose documents are its placed input's PNUs is held to them instead
    // (`input_pnus_check`): the gate's list does not name it.
    let unit = match commit.key()?.first() {
        Some(&"place_id") => "place_unit",
        Some(&"pnu") => "pnu",
        _ => return Ok(()),
    };
    if sections.is_empty()
        || commit.head.is_none()
        || !acceptance_gates::judges(COVERAGE_GATE, commit.table.as_str())?
    {
        return Ok(());
    }
    let served = coverage_of(connection, "current_rows", unit, &sections)?;
    let built = coverage_of(connection, "built", unit, &sections)?;
    let bound = coverage_bound()?;
    let found = coverage_breaches(&served, &built, &region_pairs(connection)?, bound);
    pipes::gate_verdict(
        COVERAGE_GATE,
        commit.table.as_str(),
        found.is_empty(),
        [
            ("sections".to_owned(), json!(sections)),
            ("breaches".to_owned(), json!(found)),
            (
                "bound".to_owned(),
                json!(format!(
                    "a region may lose max(section_share_drop {} of its PNUs, {} sqrt of them)",
                    bound.max_drop_fraction, bound.noise_sigmas
                )),
            ),
        ],
    )?;
    ensure!(
        found.is_empty(),
        "{}: section coverage fell by more than {:.0}% against the head \
         and its noise (the acceptance gate served_section_coverage): {}; nothing was appended",
        commit.table,
        bound.max_drop_fraction * 100.0,
        found.join("; ")
    );
    Ok(())
}

/// The digest sums one range's diff moves: what its appended rows add and the head rows they hide.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Digests {
    pub added: u128,
    pub hidden: u128,
}

impl std::ops::AddAssign for Digests {
    fn add_assign(&mut self, other: Self) {
        self.added += other.added;
        self.hidden += other.hidden;
    }
}

/// The digest sums of the range [`diff`] last left in `appended` and `current_rows`.
pub(crate) fn digests(connection: &Connection, commit: &Commit<'_>) -> anyhow::Result<Digests> {
    let key = commit.key()?.join(", ");
    let number =
        format!("CAST(('0x' || substr(row_digest, 1, {FINGERPRINT_HEX_DIGITS})) AS HUGEINT)");
    let sum = |sql: &str| -> anyhow::Result<u128> {
        let value: String = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(value.parse()?)
    };
    Ok(Digests {
        added: sum(&format!(
            "SELECT CAST(coalesce(sum({number}), 0) AS VARCHAR) FROM appended WHERE change <> 'removed'"
        ))?,
        hidden: sum(&format!(
            "SELECT CAST(coalesce(sum({number}), 0) AS VARCHAR) FROM current_rows \
             SEMI JOIN (SELECT {key} FROM appended) USING ({key})"
        ))?,
    })
}

/// The fingerprint and the current rows after the commit, from the base's, the diff of every range
/// and their summed [`Digests`] (the fingerprint sums, so it is updated by adding
/// and subtracting).
pub(crate) fn after_digests(
    commit: &Commit<'_>,
    diff: &Diff,
    digests: Digests,
) -> anyhow::Result<((u64, u128), u64)> {
    let (rows, total, current) = commit.base.as_ref().map_or((0, 0, 0), |base| {
        (base.fingerprint.0, base.fingerprint.1, base.current_records)
    });
    ensure!(
        rows == current,
        "the base records {current} current rows and a fingerprint of {rows}"
    );
    let rows = (rows + diff.added)
        .checked_sub(diff.removed)
        .context("the commit removes more keys than the table holds")?;
    let total = (total + digests.added)
        .checked_sub(digests.hidden)
        .context("the commit hides digests the base fingerprint does not hold")?;
    Ok(((rows, total), rows))
}

/// [`after_digests`] of one range: the fingerprint and the current rows after the commit.
pub(crate) fn after(
    connection: &Connection,
    commit: &Commit<'_>,
    diff: &Diff,
) -> anyhow::Result<((u64, u128), u64)> {
    after_digests(commit, diff, digests(connection, commit)?)
}

/// The SQL a partition entry of a versions table splits rows by: the 시도 of a table keyed by PNU
/// (`truncate(2, pnu)`), or an identity column of any other.
fn partition_expression(spec: &str) -> anyhow::Result<String> {
    if spec == GOLD_VERSIONS_PNU_PARTITION {
        return Ok("substr(pnu, 1, 2)".to_owned());
    }
    ensure!(
        !spec.is_empty()
            && spec
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
        "the partition {spec:?} is neither the 시도 of the PNU nor an identity column"
    );
    Ok(spec.to_owned())
}

/// Stages `appended` by the versions table's partition (the 시도 of a table laid out
/// by PNU, the identity columns of any other), each file sorted by the key (after the PNU, when the
/// table is laid out by it and keyed by the place): one file a partition value, or for a value whose rows pass [`STAGED_FILE_BYTES`] one file for each of its
/// consecutive key ranges ([`key_ranges`]). Every file holds the rows counted for it, and the files
/// together every row of `appended`.
pub(crate) fn stage(
    stage: &DuckDbParquetStage,
    shape: &foundation_publisher_core::lakehouse_data_commit::TableShape,
    run: &str,
    versions: &LakehouseTableContract,
) -> anyhow::Result<Vec<StagedFile>> {
    stage_in_ranges(stage, shape, run, versions, STAGED_FILE_BYTES)
}

/// [`stage`], cutting a partition value's rows into key ranges of at most `max_bytes`.
fn stage_in_ranges(
    stage: &DuckDbParquetStage,
    shape: &foundation_publisher_core::lakehouse_data_commit::TableShape,
    run: &str,
    versions: &LakehouseTableContract,
    max_bytes: u64,
) -> anyhow::Result<Vec<StagedFile>> {
    let connection = stage.connection();
    let rule = versions
        .current_row_latest()
        .context("the versions table has no current-row rule")?;
    let mut order = rule.key.to_vec();
    if versions
        .partition_spec
        .contains(&GOLD_VERSIONS_PNU_PARTITION)
        && order.first() != Some(&"pnu")
    {
        order.insert(0, "pnu");
    }
    let first = order
        .first()
        .with_context(|| format!("{} has an empty key", versions.table_name))?;
    let key = order.join(", ");
    let parts = versions
        .partition_spec
        .iter()
        .map(|spec| partition_expression(spec))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !parts.is_empty(),
        "{} has no partition to split its files by",
        versions.table_name
    );
    let select = parts
        .iter()
        .enumerate()
        .map(|(at, part)| format!("CAST({part} AS VARCHAR) AS part_{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    let values = connection
        .prepare(&format!(
            "SELECT DISTINCT {select} FROM appended ORDER BY ALL"
        ))?
        .query_map([], |row| {
            (0..parts.len())
                .map(|at| row.get::<_, Option<String>>(at))
                .collect::<Result<Vec<_>, _>>()
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut files = Vec::new();
    let mut staged = 0_u64;
    for values in &values {
        let mut filter = Vec::with_capacity(parts.len());
        let mut name = Vec::with_capacity(parts.len());
        for ((part, spec), value) in parts.iter().zip(versions.partition_spec).zip(values) {
            let value = value
                .as_deref()
                .with_context(|| format!("a row of {} has no {spec}", versions.table_name))?;
            if *spec == GOLD_VERSIONS_PNU_PARTITION {
                ensure!(
                    value.bytes().all(|byte| byte.is_ascii_digit()),
                    "a key starts with {value:?}, not a 시도"
                );
            } else {
                ensure!(
                    !value.is_empty()
                        && value.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
                        }),
                    "the {spec} {value:?} of {} is not a plain value",
                    versions.table_name
                );
            }
            filter.push(format!("{part} = '{value}'"));
            name.push(value);
        }
        let filter = filter.join(" AND ");
        let name = format!("{run}-{}", name.join("-"));
        let ranges = key_ranges(connection, shape, &filter, first, max_bytes)?;
        let count = ranges.len();
        for (at, range) in ranges.iter().enumerate() {
            let file = if count == 1 {
                name.clone()
            } else {
                format!("{name}-{at:04}")
            };
            files.push(stage.write_counted(
                shape,
                &format!(
                    "SELECT * EXCLUDE (change) FROM appended WHERE {filter}{} ORDER BY {key}",
                    range.filter
                ),
                &file,
                range.rows,
            )?);
            staged += range.rows;
        }
    }
    let appended: u64 =
        connection.query_row("SELECT count(*)::UBIGINT FROM appended", [], |row| {
            row.get(0)
        })?;
    ensure!(
        staged == appended,
        "the staged files of {} hold {staged} rows of the {appended} to append",
        versions.table_name
    );
    Ok(files)
}

/// Consecutive keys staged as one file.
#[derive(Debug, Eq, PartialEq)]
struct KeyRange {
    /// `""` or ` AND ...`.
    filter: String,
    rows: u64,
}

/// What the rows of one value of the first column the files are sorted by add up to.
struct KeySize {
    value: Option<String>,
    bytes: u64,
    rows: u64,
}

/// The ranges that cut the rows of `appended` under `filter` into
/// consecutive ranges of `first`, the first column the files are sorted by, each of at most `max_bytes` of column
/// text unless one value of `first` alone passes it: one range, with no filter, when the rows fit.
///
/// One file a 시도 sorted by its key ran `DuckDB` out of memory on 서울's
/// 641,810 실거래 documents (2026-12-11, run 3f251371: 9.4 GiB): its sort does not spill rows that
/// hold strings of about 4 KB or more, where the same bytes in shorter strings sort under the same
/// limit (duckdb/duckdb#30189, 1.5.6 to 2.0.1). Sorted a range at a time, each file is still sorted
/// by the key, the files of a value follow one another, and none passes the size a commit reads
/// whole. `max_bytes` is a constant, not the engine's memory, so the same batch
/// cuts the same files on any task.
///
/// Remove the cut for the size a commit reads alone (`write_split`'s bound) once the `DuckDB` this
/// crate bundles carries the fix of duckdb/duckdb#30189.
fn key_ranges(
    connection: &Connection,
    shape: &foundation_publisher_core::lakehouse_data_commit::TableShape,
    filter: &str,
    first: &str,
    max_bytes: u64,
) -> anyhow::Result<Vec<KeyRange>> {
    for name in shape
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .chain([first])
    {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
            "column {name:?} is not a plain identifier"
        );
    }
    let bytes = shape
        .fields
        .iter()
        .map(|field| format!("coalesce(strlen(CAST(\"{}\" AS VARCHAR)), 0)", field.name))
        .collect::<Vec<_>>()
        .join(" + ");
    let cast = format!("CAST(\"{first}\" AS VARCHAR)");
    let sizes = connection
        .prepare(&format!(
            "SELECT {cast}, sum({bytes})::UBIGINT, count(*)::UBIGINT FROM appended \
             WHERE {filter} GROUP BY 1 ORDER BY 1"
        ))?
        .query_map([], |row| {
            Ok(KeySize {
                value: row.get(0)?,
                bytes: row.get(1)?,
                rows: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    cut(sizes, &cast, max_bytes)
}

/// [`key_ranges`] of the values of `column` in `sizes`.
///
/// The order is checked here, not taken from the engine: cuts out of order make ranges that overlap
/// and ranges no row is in (duckdb/duckdb#30665).
fn cut(sizes: Vec<KeySize>, column: &str, max_bytes: u64) -> anyhow::Result<Vec<KeyRange>> {
    if sizes.iter().map(|size| size.bytes).sum::<u64>() <= max_bytes {
        return Ok(vec![KeyRange {
            filter: String::new(),
            rows: sizes.iter().map(|size| size.rows).sum(),
        }]);
    }
    let quoted = |value: &str| format!("'{}'", value.replace('\'', "''"));
    let mut ranges = Vec::new();
    let mut range = KeyRange {
        filter: String::new(),
        rows: 0,
    };
    let mut held = 0_u64;
    let mut before: Option<String> = None;
    for KeySize { value, bytes, rows } in sizes {
        let value = value.with_context(|| {
            format!("a row has no {column}: its rows cannot be cut into key ranges")
        })?;
        ensure!(
            before.as_ref().is_none_or(|before| *before < value),
            "DuckDB answered the values of {column} out of order ({value:?} after {before:?}): \
             they cannot be cut into key ranges"
        );
        if held > 0 && held.saturating_add(bytes) > max_bytes {
            let at = quoted(&value);
            range.filter.push_str(&format!(" AND {column} < {at}"));
            ranges.push(std::mem::replace(
                &mut range,
                KeyRange {
                    filter: format!(" AND {column} >= {at}"),
                    rows: 0,
                },
            ));
            held = 0;
        }
        held = held.saturating_add(bytes);
        range.rows += rows;
        before = Some(value);
    }
    ranges.push(range);
    Ok(ranges)
}

/// Appends the staged files while `main` is still the diff's head, with `diff`'s row account (the
/// diffs of every range the files hold). A response lost after the commit landed is read back from
/// the table: the head then records this run's batch.
pub(crate) async fn append(
    committer: &LakehouseDataCommitter,
    catalog: &IcebergRestCatalog,
    commit: &Commit<'_>,
    files: &[StagedFile],
    run: &str,
    summary: BTreeMap<String, String>,
    diff: &Diff,
) -> anyhow::Result<i64> {
    let account = diff.account(commit.versions);
    let already_ingested = catalog
        .load_ingested_batch_objects(commit.table)
        .await?
        .with_context(|| format!("{} does not exist", commit.table))?;
    let batch = [run.to_owned()];
    let outcome = committer
        .append_at_head(
            DataAppend {
                table_name: commit.table,
                contract: commit.versions,
                files,
                batch: &batch,
                already_ingested: &already_ingested,
                summary,
                account: &account,
            },
            commit.head,
        )
        .await;
    match outcome {
        Ok(AppendOutcome::Appended { snapshot, .. }) => Ok(snapshot.snapshot_id),
        Ok(AppendOutcome::AlreadyIngested) => head_holding(catalog, commit.table, run).await,
        Err(error) if error.downcast_ref::<HeadMoved>().is_some() => {
            // Our own commit, whose answer was lost, moved the head: the table is the record.
            match head_holding(catalog, commit.table, run).await {
                Ok(snapshot) => Ok(snapshot),
                Err(_) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// The snapshot of `main`'s lineage that records batch `run`.
async fn head_holding(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
    run: &str,
) -> anyhow::Result<i64> {
    catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .iter()
        .find(|snapshot| {
            snapshot
                .ingested_objects()
                .iter()
                .any(|object| object == run)
        })
        .map(|snapshot| snapshot.snapshot_id)
        .with_context(|| format!("no snapshot of {table} records batch {run}"))
}

/// Moves `tag` of `table` to `snapshot`: a tag is never moved in place (`create_tag`), so the old
/// one is removed while it still names its snapshot, then the new one made.
async fn move_tag(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
    tag: &str,
    snapshot: i64,
) -> anyhow::Result<()> {
    let refs = catalog
        .load_snapshot_refs(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    match refs.refs.get(tag) {
        Some(existing) if existing.kind == "tag" && existing.snapshot_id == snapshot => {
            return Ok(())
        }
        Some(existing) if existing.kind == "tag" => {
            catalog.remove_tag(table, tag, existing.snapshot_id).await?;
        }
        Some(existing) => bail!("{table} has a {} named {tag}", existing.kind),
        None => {}
    }
    catalog.create_tag(table, tag, snapshot).await?;
    Ok(())
}

/// Pins what the next run plans from: the build tag on `build`, the input tag
/// on each input's pin. Every run does it after its plan as well, so a run that died between its
/// commit and its tags is mended by the next, even one with nothing to do. On the Lakekeeper
/// catalog the run may only read its inputs: the commit records the pins
/// ([`SOURCE_SNAPSHOTS_PROPERTY`]) and the maintenance job keeps them under the same input tag
/// before it expires the input (revision 2026-12-05; W129).
pub(crate) async fn pin(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
    build: i64,
    pins: &BTreeMap<String, i64>,
) -> anyhow::Result<Value> {
    move_tag(catalog, table, BUILD_TAG, build).await?;
    let input_tag = format!("{INPUT_TAG_PREFIX}{}", table.replace('.', "-"));
    if catalog.has_table_source() {
        return Ok(
            json!({"build": build, "input_tag": input_tag, "inputs": pins.len(), "inputs_kept_by": "maintenance"}),
        );
    }
    for (input, snapshot) in pins {
        move_tag(
            catalog,
            foundation_publisher_core::lakehouse_catalog::contract_table(input)?,
            &input_tag,
            *snapshot,
        )
        .await?;
    }
    Ok(json!({"build": build, "input_tag": input_tag, "inputs": pins.len()}))
}

// one-off: until the last served Gold has moved to its `_versions` table (no lane line says
// `versions_table` while it serves the replaced table): `Shadow`, `shadow`, `shadow_of`,
// and the shadow branch of `planned_inputs` go with it.
/// What a versions table is built from while its lane still serves the table it replaces: the
/// inputs that table's newest build read, so the takeover verdict compares two engines over one
/// set of inputs, and so that every key is built the first time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Shadow {
    /// The served table it replaces (`gold.<x>` of `gold.<x>_versions`).
    pub replaced: String,
    /// The replaced table's commit its build tag names.
    pub build: i64,
    /// The input pins that commit records. An input that build did not read is absent here, and
    /// the shadow reads it at its head ([`planned_inputs`]).
    pub pins: BTreeMap<String, i64>,
    /// The served parcel edition that commit was built from, if it records one.
    pub served_edition: Option<String>,
}

/// The replaced table of a versions table.
fn replaced_of(versions: &str) -> anyhow::Result<&'static str> {
    lakehouse_domain::replaced_of(versions)
        .with_context(|| format!("{versions} is no versions table the contracts pair with a Gold"))
}

/// The shadow of `versions` while its lane serves `served`, from the replaced table's build tag and
/// `main` lineage; `None` once the lane serves `versions` itself (its pins are the input heads).
///
/// # Errors
/// Refuses a lane that serves neither table, and a replaced table whose build tag names no commit
/// of its `main` lineage or one that records no input pins: there is nothing to compare with.
pub(crate) fn shadow(
    versions: &str,
    served: &str,
    build_tag: Option<&lakehouse_infrastructure::IcebergSnapshotRef>,
    history: &[IcebergSnapshotSummary],
) -> anyhow::Result<Option<Shadow>> {
    if served == versions {
        return Ok(None);
    }
    let replaced = replaced_of(versions)?;
    ensure!(
        served == replaced,
        "the lane serves {served}, neither {versions} nor the {replaced} it replaces"
    );
    let tag = build_tag
        .filter(|tag| tag.kind == "tag")
        .with_context(|| format!("{replaced} has no {BUILD_TAG} tag: no build to shadow"))?;
    let commit = history
        .iter()
        .find(|snapshot| snapshot.snapshot_id == tag.snapshot_id)
        .with_context(|| {
            format!(
                "{replaced}'s {BUILD_TAG} names snapshot {}, not in its main lineage",
                tag.snapshot_id
            )
        })?;
    let pins = commit.source_snapshots();
    ensure!(
        !pins.is_empty(),
        "{replaced} snapshot {} records no {SOURCE_SNAPSHOTS_PROPERTY}",
        commit.snapshot_id
    );
    Ok(Some(Shadow {
        replaced: replaced.to_owned(),
        build: commit.snapshot_id,
        pins,
        served_edition: commit.summary.get(SERVED_EDITION_PROPERTY).cloned(),
    }))
}

/// [`shadow`], read from the catalog: the replaced table's refs and `main` lineage.
pub(crate) async fn shadow_of(
    catalog: &IcebergRestCatalog,
    versions: &str,
    served: &str,
) -> anyhow::Result<Option<Shadow>> {
    if served == versions {
        return Ok(None);
    }
    let replaced = replaced_of(versions)?;
    let refs = catalog
        .load_snapshot_refs(foundation_publisher_core::lakehouse_catalog::contract_table(replaced)?)
        .await?
        .with_context(|| format!("{replaced} does not exist"))?;
    let history = catalog
        .load_main_snapshot_history(
            foundation_publisher_core::lakehouse_catalog::contract_table(replaced)?,
        )
        .await?
        .with_context(|| format!("{replaced} does not exist"))?;
    shadow(versions, served, refs.refs.get(BUILD_TAG), &history)
}

/// The pins one run of `versions` builds from, and its shadow, if any: while its lane serves the
/// replaced table, the replaced table's build-tag commit's, and an input that build did not read at
/// its head; otherwise every input at its head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Planned {
    pub pins: BTreeMap<String, i64>,
    pub shadow: Option<Shadow>,
}

/// What an input that is not ready is said to be.
pub(crate) const NOT_LOADED: &str =
    "is not loaded yet: it holds no rows, or its rebuild is not published";

/// [`Planned`] of `versions` whose lane serves `served`. An input the build reads holds no
/// row yet, or is being rebuilt (its own load comes first): the run waits for it rather than fails
/// (`kind_versions_build::run`). A table born empty
/// (`lakehouse_domain::lakehouse::BORN_EMPTY_TABLES`) is no such input: it is read empty.
#[derive(Debug)]
pub(crate) struct InputNotReady(pub(crate) String);

impl std::fmt::Display for InputNotReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {NOT_LOADED}", self.0)
    }
}

impl std::error::Error for InputNotReady {}

pub(crate) async fn planned_inputs(
    catalog: &IcebergRestCatalog,
    versions: &str,
    served: &str,
    inputs: &[&str],
) -> anyhow::Result<Planned> {
    let shadow = shadow_of(catalog, versions, served).await?;
    let mut pins = shadow
        .as_ref()
        .map(|shadow| shadow.pins.clone())
        .unwrap_or_default();
    // An input the replaced build did not read has no pin to compare over (the unit prices' Spark
    // build read neither the served parcels nor the code change table the shared renumbering
    // reads): it is read at its head, as an input is once the lane is no shadow.
    let unpinned: Vec<&str> = inputs
        .iter()
        .copied()
        .filter(|input| !pins.contains_key(*input))
        .collect();
    for input in unpinned {
        let pin = match catalog
            .load_input_pin(foundation_publisher_core::lakehouse_catalog::contract_table(input)?)
            .await
        {
            Err(LakehouseError::InputRebuilding { .. }) => {
                return Err(anyhow::Error::new(InputNotReady(input.to_owned())))
            }
            pin => pin?,
        };
        match pin {
            Some(Some(head)) => {
                pins.insert(input.to_owned(), head);
            }
            // A table born empty that holds no row holds no event yet: it is read empty and
            // pinned from its first commit, which moves the build then.
            Some(None) if lakehouse_domain::lakehouse::BORN_EMPTY_TABLES.contains(&input) => {}
            _ => return Err(anyhow::Error::new(InputNotReady(input.to_owned()))),
        }
    }
    Ok(Planned { pins, shadow })
}

/// The current tables a run reads beside its inputs: for each pinned input that
/// keeps one, the snapshot of its current table that holds the input's current rows at its pin
/// (`IcebergRestCatalog::load_current_pin`), under the current table's name. They are no pins of
/// the build (the current table's rows are its input's at that pin): the run's `NearbyPins` carry
/// them, and its commit records them apart ([`CURRENT_SNAPSHOTS_PROPERTY`]).
///
/// `Ok(Err(why))` when an input's current table stands at none: the run reads no history in its
/// place (fail-closed, coordinator 2026-12-18) and is held (`gold_versions_support::held`) until the owner's approved
/// national run builds it (§8).
///
/// # Errors
/// The catalog does not answer.
pub(crate) async fn current_pins(
    catalog: &IcebergRestCatalog,
    pins: &BTreeMap<String, i64>,
) -> anyhow::Result<Result<BTreeMap<String, i64>, String>> {
    let mut currents = BTreeMap::new();
    let mut unbuilt = Vec::new();
    for (input, pin) in pins {
        let Some(contract) =
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(input)
        else {
            continue;
        };
        let Some(current) = contract.current_table() else {
            continue;
        };
        match catalog.load_current_pin(contract, *pin).await? {
            Some(snapshot) => {
                currents.insert(current.table_name.to_string(), snapshot);
            }
            None => unbuilt.push(format!("{} (input {input} pin {pin})", current.table_name)),
        }
    }
    if unbuilt.is_empty() {
        Ok(Ok(currents))
    } else {
        Ok(Err(format!("current-table-unbuilt {}", unbuilt.join(", "))))
    }
}

/// The inputs whose pin moved from `base`'s, and every input `base` does not pin.
pub(crate) fn moved(base: &Base, pins: &BTreeMap<String, i64>) -> BTreeSet<String> {
    pins.iter()
        .filter(|(input, snapshot)| base.pins.get(*input) != Some(*snapshot))
        .map(|(input, _)| input.clone())
        .collect()
}

/// The `moved` inputs whose `base` pin their table no longer holds (`held`: the snapshots each
/// table's metadata holds), with that pin. An input that keeps a current table (`currents`: input to
/// its current table's name) is read at the base through the current table the base read, so it is
/// lost too when the base records none or that table no longer holds it.
///
/// A partial run reads each moved input again at its base pin, to find the keys it changes. A pin
/// the table expired before the maintenance job kept it under the input tag cannot be read, so the
/// run builds every key instead, which reads no base side and appends only the keys whose digest
/// changed (W129 2026-12-10: `silver.land_characteristic` no longer held the 실거래 build's pin;
/// five partial attempts of 27 minutes each failed on that one read).
pub(crate) fn lost(
    base: &Base,
    moved: &BTreeSet<String>,
    currents: &BTreeMap<String, String>,
    held: &BTreeMap<String, BTreeSet<i64>>,
) -> BTreeMap<String, i64> {
    let holds =
        |table: &str, snapshot: i64| held.get(table).is_some_and(|ids| ids.contains(&snapshot));
    moved
        .iter()
        .filter_map(|input| {
            let pin = *base.pins.get(input)?;
            let current_kept = currents.get(input).is_none_or(|current| {
                base.currents
                    .get(current)
                    .is_some_and(|snapshot| holds(current.as_str(), *snapshot))
            });
            let kept = holds(input.as_str(), pin) && current_kept;
            (!kept).then(|| (input.clone(), pin))
        })
        .collect()
}

/// [`lost`], reading the snapshots each moved input that `base` pins still holds.
///
/// # Errors
/// The catalog does not answer, or a moved input no longer exists.
pub(crate) async fn lost_pins(
    catalog: &IcebergRestCatalog,
    base: &Base,
    moved: &BTreeSet<String>,
) -> anyhow::Result<BTreeMap<String, i64>> {
    let currents: BTreeMap<String, String> = moved
        .iter()
        .filter_map(|input| {
            let current =
                lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(input)?
                    .current_table()?;
            Some((input.clone(), current.table_name.to_string()))
        })
        .collect();
    let mut held = BTreeMap::new();
    for table in moved
        .iter()
        .filter(|input| base.pins.contains_key(*input))
        .chain(currents.values())
    {
        let refs = catalog
            .load_snapshot_refs(
                foundation_publisher_core::lakehouse_catalog::contract_table(table)?,
            )
            .await?
            .with_context(|| format!("{table} does not exist"))?;
        held.insert(table.clone(), refs.snapshot_ids.into_iter().collect());
    }
    Ok(lost(base, moved, &currents, &held))
}

#[cfg(test)]
mod tests;
