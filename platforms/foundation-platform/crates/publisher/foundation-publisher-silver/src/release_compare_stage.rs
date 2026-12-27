//! What a release appends to `main`, compared on `DuckDB`.
//!
//! A Silver refresh lane holds its release as a local copy (the table's columns) and compares it
//! with the current rows of `main` at one pinned snapshot, bucket by bucket: every row of a key
//! that is new or whose rows changed, and one removal marker per key that has current rows and
//! none in the release. It was the Spark job `silver_release_compare.py`; the rule is that job's,
//! in `release_compare_stage/compare.sql`.
//!
//! Which rows are current is the table contract's query. This module only
//! hands it a narrow projection of `main` (the key, the order columns and one fingerprint per
//! row), so the rank window never carries a content column.

use std::path::Path;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::{acceptance_gates, pipes};
use lakehouse_domain::LakehouseTableContract;
use serde_json::json;

use crate::{
    data_go_kr_file_data_stage::{column_names, epoch, literal},
    duckdb_parquet_stage::{sql_path, DuckDbParquetStage},
    silver_changes::REMOVED,
};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "2";

/// The gate that holds a table whose units only gain records to them.
pub const HISTORY_GATE: &str = "silver_history_shrink";
mod fold;
pub use fold::{fold, TIMES_COLUMN};
pub mod past;
const COMPARE_SQL: &str = include_str!("release_compare_stage/compare.sql");
/// Written by the load, never by the source: comparing them would make every row look changed.
const LOAD_COLUMNS: [&str; 3] = ["source_record_id", "source_snapshot_id", "ingested_at_utc"];
const INSTANT_COLUMN: &str = "ingested_at_utc";

/// How one table's releases are compared: its row key, its order of versions and its content.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompareRule {
    /// The row key.
    pub key: Vec<&'static str>,
    /// What orders a key's versions, newest first: `[edition, ingested_at_utc]` or the instant
    /// alone.
    pub newest_first: Vec<&'static str>,
    /// The column a removal marker sets.
    pub removal_column: &'static str,
    /// The column a release's edition is in; `None` for a table ordered by its instant alone.
    pub edition_column: Option<&'static str>,
    /// The columns a row's content is (the lane contract's `compare.content_columns`).
    pub content: Vec<String>,
}

impl CompareRule {
    /// The rule of `contract` for a lane that compares `content`.
    ///
    /// # Errors
    /// The table keeps no newest row per key with a removal column, selects its current rows by
    /// a predicate, orders its versions another way than a compare can stamp, or `content` names
    /// a column that is not its own source column.
    pub fn of(contract: &LakehouseTableContract, content: &[String]) -> anyhow::Result<Self> {
        let table = contract.table_name;
        let latest = contract
            .current_row_latest()
            .with_context(|| format!("{table} keeps no newest row per key to compare with"))?;
        let removal_column = latest.removal_column.with_context(|| {
            format!("{table} declares no removal column to append changes under")
        })?;
        ensure!(
            contract.current_row_predicate.is_none(),
            "{table} selects its current rows by a predicate: the narrow compare does not carry its columns"
        );
        let (last, editions) = latest
            .newest_first
            .split_last()
            .with_context(|| format!("{table} orders its versions by nothing"))?;
        ensure!(
            *last == INSTANT_COLUMN && editions.len() <= 1 && !editions.contains(&INSTANT_COLUMN),
            "a compared table orders its versions by [edition, {INSTANT_COLUMN}] or [{INSTANT_COLUMN}], not {:?}",
            latest.newest_first
        );
        let names = column_names(contract);
        let unknown: Vec<&String> = content
            .iter()
            .filter(|column| !names.contains(&column.as_str()))
            .collect();
        let loaded: Vec<&String> = content
            .iter()
            .filter(|column| {
                let column = column.as_str();
                latest.key.contains(&column)
                    || LOAD_COLUMNS.contains(&column)
                    || latest.newest_first.contains(&column)
                    || column == removal_column
            })
            .collect();
        ensure!(
            !content.is_empty() && unknown.is_empty() && loaded.is_empty(),
            "{table} content columns must be its own source columns, not its key or load columns: \
             unknown {unknown:?}, not content {loaded:?}"
        );
        Ok(Self {
            key: latest.key.to_vec(),
            newest_first: latest.newest_first.to_vec(),
            removal_column,
            edition_column: editions.first().copied(),
            content: content.to_vec(),
        })
    }

    /// `release` as its commit leaves it: every row under one instant and one edition ([`stamped`]).
    ///
    /// An export gives each row its own instant, so of two rows of one key the release's copy would
    /// keep the later alone while the table keeps both.
    #[must_use]
    pub fn as_committed(&self, release: &str) -> String {
        let one = self
            .newest_first
            .iter()
            .map(|column| format!("(SELECT max({column}) FROM {release}) AS {column}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("(SELECT * REPLACE ({one}) FROM {release})")
    }
}

/// What every row a compare appends is stamped with, changed row and marker alike.
#[derive(Clone, Copy, Debug)]
pub struct Stamp<'a> {
    /// The release's `source_snapshot_id`: what a marker carries.
    pub source_snapshot_id: &'a str,
    /// The release's edition, for a table ordered by one.
    pub edition: Option<&'a str>,
    /// One instant for the run: a marker outranks the row it removes.
    pub run_at: DateTime<Utc>,
}

/// One bucket of keys: the leading characters of the key's first column.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Bucket {
    /// The rows whose key column is null.
    Null,
    /// The rows whose key column starts with this; shorter than the bucket length, it is the
    /// whole value, so no value is in two buckets.
    Prefix(String),
    /// The compare is not split: every row.
    All,
}

impl Bucket {
    /// The rows of the bucket, as a predicate over `column` for buckets of `length` characters.
    #[must_use]
    pub fn predicate(&self, column: &str, length: u32) -> String {
        match self {
            Self::All => "TRUE".to_owned(),
            Self::Null => format!("{column} IS NULL"),
            Self::Prefix(prefix)
                if u32::try_from(prefix.chars().count()).is_ok_and(|n| n < length) =>
            {
                format!("{column} = {}", literal(prefix))
            }
            Self::Prefix(prefix) => format!("starts_with({column}, {})", literal(prefix)),
        }
    }

    /// How the bucket is named in a summary: JSON, so the null bucket and `""` stay apart.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::All => "\"*\"".to_owned(),
            Self::Null => "null".to_owned(),
            Self::Prefix(prefix) => serde_json::Value::String(prefix.clone()).to_string(),
        }
    }
}

/// The buckets `sides` hold, null first, then in order: the same order on every run.
///
/// `sides` are relations with the key column (the release, and `main` unless the release states
/// only its own buckets); only that column is read.
///
/// # Errors
/// `DuckDB` fails a read.
pub fn buckets(
    stage: &DuckDbParquetStage,
    rule: &CompareRule,
    sides: &[&str],
    length: u32,
) -> anyhow::Result<Vec<Bucket>> {
    if length == 0 {
        return Ok(vec![Bucket::All]);
    }
    let column = rule.key[0];
    let mut found = std::collections::BTreeSet::new();
    for side in sides {
        let mut statement = stage.connection().prepare(&format!(
            "SELECT DISTINCT substr({column}, 1, {length}) FROM {side}"
        ))?;
        let prefixes = statement
            .query_map([], |row| row.get::<_, Option<String>>(0))?
            .collect::<Result<Vec<_>, _>>()
            .context("DuckDB failed to read the buckets")?;
        found.extend(
            prefixes
                .into_iter()
                .map(|prefix| prefix.map_or(Bucket::Null, Bucket::Prefix)),
        );
    }
    Ok(found.into_iter().collect())
}

/// What one bucket's compare found.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BucketChanges {
    /// Keys that are new or whose rows changed: every release row of theirs is appended.
    pub changed_keys: u64,
    /// Keys with current rows and none in the release: one removal marker each.
    pub removed_keys: u64,
    /// Of the changed keys, those with fewer rows than their current ones: a table that still holds
    /// equal rows loses them once, on the first release folded.
    pub fewer_row_keys: u64,
}

/// One number for a row's `columns`. Null-ness is hashed apart from the value, so a null and an
/// empty string differ.
fn fingerprint<C: AsRef<str>>(columns: &[C]) -> String {
    let names: Vec<&str> = columns.iter().map(AsRef::as_ref).collect();
    format!(
        "hash({}, {})",
        names
            .iter()
            .map(|column| format!("{column} IS NULL"))
            .collect::<Vec<_>>()
            .join(", "),
        names.join(", ")
    )
}

/// The key matched null-safe between two aliases.
fn same(rule: &CompareRule, left: &str, right: &str) -> String {
    rule.key
        .iter()
        .map(|key| format!("{left}.{key} IS NOT DISTINCT FROM {right}.{key}"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// What picks a key's current rows: the key, the order columns and the removal column, each once.
fn narrow(rule: &CompareRule) -> String {
    let mut columns: Vec<&str> = Vec::new();
    for column in rule
        .key
        .iter()
        .chain(&rule.newest_first)
        .chain(std::iter::once(&rule.removal_column))
    {
        if !columns.contains(column) {
            columns.push(column);
        }
    }
    columns.join(", ")
}

/// The key's columns under `alias`.
fn qualified(rule: &CompareRule, alias: &str) -> String {
    rule.key
        .iter()
        .map(|key| format!("{alias}.{key}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The table's edition column and `stamp`'s edition as a value of it, `None` for a table ordered by its instant alone.
///
/// # Errors
/// The table's edition is neither text nor an instant, or the stamp names none where the table is ordered by one.
fn edition_value(
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    stamp: Stamp<'_>,
) -> anyhow::Result<Option<(&'static str, String)>> {
    let Some(column) = rule.edition_column else {
        return Ok(None);
    };
    let kind = contract
        .columns
        .iter()
        .find(|declared| declared.name == column)
        .map(|declared| declared.logical_type);
    let Some(edition) = stamp.edition.filter(|edition| !edition.is_empty()) else {
        bail!(
            "a release of a table ordered by {column} names its edition ({})",
            contract.table_name
        );
    };
    let value = match kind {
        Some("string") => literal(edition),
        // The edition's text is UTC `yyyy-MM-dd HH:mm:ss` (`edition_text`); no time zone
        // database is loaded, so it goes back through a plain timestamp's microseconds.
        Some("timestamp") => format!(
            "to_timestamp(epoch_us(CAST({} AS TIMESTAMP)) // 1000000)",
            literal(edition)
        ),
        other => bail!(
            "{}: the edition column {column} is {other:?}; a compare stamps a text or an instant edition",
            contract.table_name
        ),
    };
    Ok(Some((column, value)))
}

/// `compare.sql` for one bucket: `release` and `main` are relations of the table's columns
/// (`main` pinned by the caller, with every contract column), `in_bucket` the bucket's predicate.
///
/// # Errors
/// The table's edition is not text, or the release names none where the table is ordered by one.
// `{name}` is a placeholder of the SQL text, not a format argument. One template, its parameters
// rendered in one place.
#[allow(clippy::literal_string_with_formatting_args, clippy::too_many_lines)]
pub fn render(
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    release: &str,
    main: &str,
    in_bucket: &str,
    stamp: Stamp<'_>,
) -> anyhow::Result<String> {
    let latest = contract
        .current_row_latest()
        .context("a compared table keeps a newest row per key")?;
    let columns = column_names(contract);
    let edition = edition_value(contract, rule, stamp)?;
    let same = |left: &str, right: &str| same(rule, left, right);
    let qualified = |alias: &str| qualified(rule, alias);
    let fingerprint = fingerprint(&rule.content);
    let narrow_source = format!(
        "(SELECT {}, {fingerprint} AS rc_fp FROM {main} WHERE {in_bucket}) rc_narrow",
        narrow(rule)
    );
    let full_source = format!(
        "(SELECT * FROM (SELECT * FROM {main}) g WHERE {in_bucket} AND EXISTS (SELECT 1 FROM rc_removed k WHERE {})) rc_gone",
        same("k", "g")
    );
    let key_and_fingerprint: Vec<&str> = rule
        .key
        .iter()
        .copied()
        .chain(std::iter::once("rc_fp"))
        .collect();
    let mut sql = COMPARE_SQL.to_owned();
    for (name, value) in [
        ("{release}", release.to_owned()),
        (
            "{current_narrow}",
            latest.current_rows_sql(&narrow_source, &key_and_fingerprint, "TRUE"),
        ),
        (
            "{current_full}",
            latest.current_rows_sql(&full_source, &columns, "TRUE"),
        ),
        ("{key}", rule.key.join(", ")),
        ("{s_key}", qualified("s")),
        ("{c_key}", qualified("c")),
        ("{m_key}", qualified("m")),
        ("{same_s_c}", same("s", "c")),
        ("{same_k_r}", same("k", "r")),
        ("{fingerprint}", fingerprint),
        (
            "{stamped}",
            stamped(&columns, rule, edition.as_ref(), stamp, "r", false),
        ),
        (
            "{marker}",
            stamped(&columns, rule, edition.as_ref(), stamp, "m", true),
        ),
        ("{marker_order}", marker_order(&columns, rule)),
    ] {
        sql = sql.replace(name, &value);
    }
    Ok(sql)
}

/// A row's columns as the compare appends them: the run's instant and the release's edition on
/// every row; on a marker also the removal value and the release's `source_snapshot_id`.
fn stamped(
    columns: &[&str],
    rule: &CompareRule,
    edition: Option<&(&str, String)>,
    stamp: Stamp<'_>,
    alias: &str,
    marker: bool,
) -> String {
    columns
        .iter()
        .map(|column| {
            if *column == INSTANT_COLUMN {
                return format!("{} AS {column}", epoch(stamp.run_at));
            }
            if let Some((edition_column, value)) = edition {
                if column == edition_column {
                    return format!("{value} AS {column}");
                }
            }
            if marker && *column == rule.removal_column {
                return format!("'{REMOVED}' AS {column}");
            }
            if marker && *column == "source_snapshot_id" {
                return format!("{} AS {column}", literal(stamp.source_snapshot_id));
            }
            format!("{alias}.{column}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The content columns, then every other column: one order, so no two rows of a key tie.
fn marker_order(columns: &[&str], rule: &CompareRule) -> String {
    rule.content
        .iter()
        .map(String::as_str)
        .chain(
            columns
                .iter()
                .copied()
                .filter(|column| !rule.content.iter().any(|content| content == column)),
        )
        .map(|column| format!("m.{column}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Compares one bucket and leaves its rows as the view `rc_changes` (the table's columns).
///
/// The rows are not materialised: the caller reads the view once, when it writes the bucket's
/// file, and takes the row counts from that file.
///
/// # Errors
/// What [`render`] refuses, or a `DuckDB` failure.
pub fn compare_bucket(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    release: &str,
    main: &str,
    in_bucket: &str,
    stamp: Stamp<'_>,
) -> anyhow::Result<BucketChanges> {
    let sql = render(contract, rule, release, main, in_bucket, stamp)?;
    stage.connection().execute_batch(&sql).with_context(|| {
        format!(
            "DuckDB failed to compare a bucket of {}",
            contract.table_name
        )
    })?;
    let same = rule
        .key
        .iter()
        .map(|key| format!("s.{key} IS NOT DISTINCT FROM c.{key}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let (changed, removed, fewer): (i64, i64, i64) = stage.connection().query_row(
        &format!(
            "SELECT (SELECT count(*) FROM rc_changed), (SELECT count(*) FROM rc_removed), \
             (SELECT count(*) FROM rc_staged s JOIN rc_current c ON {same} WHERE s.rc_n < c.rc_n)"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(BucketChanges {
        changed_keys: u64::try_from(changed)?,
        removed_keys: u64::try_from(removed)?,
        fewer_row_keys: u64::try_from(fewer)?,
    })
}

/// What a release does to the records a table's units already hold (the unit: the row key's first
/// column, which every bucket is cut by, so the buckets' counts add up to the table's).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct HistoryChange {
    /// Units with current rows.
    pub units: u64,
    /// Those the release would leave with fewer records than they hold, or none.
    pub shrunk_units: u64,
    /// Current keys.
    pub records: u64,
    /// Those the release gives another content.
    pub rewritten_records: u64,
}

impl HistoryChange {
    /// Adds what the bucket [`compare_bucket`] just compared does.
    ///
    /// # Errors
    /// `DuckDB` fails.
    pub fn add_bucket(
        &mut self,
        stage: &DuckDbParquetStage,
        rule: &CompareRule,
    ) -> anyhow::Result<()> {
        let (unit, key) = (rule.key[0], rule.key.join(", "));
        let counted: [i64; 4] = stage.connection().query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE coalesce(s.records, 0) < c.records), \
                 CAST(coalesce(sum(c.records), 0) AS BIGINT), \
                 (SELECT count(*) FROM (SELECT {key} FROM rc_changed INTERSECT SELECT {key} FROM rc_current)) \
                 FROM (SELECT {unit} AS unit, count(*) AS records FROM rc_current GROUP BY {unit}) c \
                 LEFT JOIN (SELECT {unit} AS unit, count(*) AS records FROM rc_staged GROUP BY {unit}) s \
                 ON s.unit IS NOT DISTINCT FROM c.unit"
            ),
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )?;
        self.units += u64::try_from(counted[0])?;
        self.shrunk_units += u64::try_from(counted[1])?;
        self.records += u64::try_from(counted[2])?;
        self.rewritten_records += u64::try_from(counted[3])?;
        Ok(())
    }

    /// Refuses a release that would leave more of `table`'s units with fewer records than the gate
    /// admits, and reports the verdict with every count as the table's check. The rewritten records
    /// are shown, not judged.
    ///
    /// # Errors
    /// The share is past the gate's bound, or the list names no bound for the table.
    #[allow(clippy::cast_precision_loss)] // counts far below 2^52
    pub fn check(&self, table: &str) -> anyhow::Result<()> {
        let bound = acceptance_gates::threshold_for(HISTORY_GATE, table)?;
        let share = |part: u64, whole: u64| part as f64 / whole.max(1) as f64;
        let shrunk = share(self.shrunk_units, self.units);
        let kept = bound.admits(shrunk);
        pipes::gate_verdict(
            HISTORY_GATE,
            table,
            kept,
            [
                ("units".to_owned(), json!(self.units)),
                ("shrunk_units".to_owned(), json!(self.shrunk_units)),
                ("shrunk_share".to_owned(), json!(shrunk)),
                ("bound".to_owned(), json!(bound.to_string())),
                ("records".to_owned(), json!(self.records)),
                (
                    "rewritten_records".to_owned(),
                    json!(self.rewritten_records),
                ),
                (
                    "rewritten_share".to_owned(),
                    json!(share(self.rewritten_records, self.records)),
                ),
            ],
        )?;
        ensure!(
            kept,
            "refusing the release of {table}: it would leave {} of {} units with fewer records than \
             they hold (the acceptance gate {HISTORY_GATE} admits a share {bound})",
            self.shrunk_units,
            self.units
        );
        Ok(())
    }
}

/// A lane's `compare.geometry_tolerance`: a key whose only differing content is the geometry's
/// checksum is unchanged when the two geometries are one shape within `metres`.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryTolerance {
    /// The WKB column, outside the content.
    pub geometry: String,
    /// Its checksum, a content column.
    pub checksum: String,
    /// The tolerance, above 0 and at most 1.
    pub metres: f64,
}

impl GeometryTolerance {
    /// `GEOMETRY,CHECKSUM,METRES`, as the lane contract renders it.
    ///
    /// # Errors
    /// The text is not that, the metres are not above 0 and at most 1 (a wider tolerance would
    /// hide real boundary changes), the checksum is not a content column of `rule`, or the
    /// geometry is a content column or no column of `contract`.
    pub fn parse(
        raw: &str,
        contract: &LakehouseTableContract,
        rule: &CompareRule,
    ) -> anyhow::Result<Self> {
        let parts: Vec<&str> = raw.split(',').collect();
        let [geometry, checksum, metres] = parts.as_slice() else {
            bail!("a geometry tolerance is GEOMETRY,CHECKSUM,METRES, not {raw:?}");
        };
        let metres: f64 = metres
            .parse()
            .with_context(|| format!("the tolerance of {raw:?} is not a number"))?;
        ensure!(
            metres > 0.0 && metres <= 1.0,
            "a geometry tolerance of {metres} m is not above 0 and at most 1"
        );
        ensure!(
            rule.content.iter().any(|column| column == checksum)
                && !rule.content.iter().any(|column| column == geometry)
                && column_names(contract).contains(geometry),
            "{}: the geometry tolerance compares {geometry}, a column outside the content, when {checksum}, a content column, is the only difference",
            contract.table_name
        );
        Ok(Self {
            geometry: (*geometry).to_owned(),
            checksum: (*checksum).to_owned(),
            metres,
        })
    }
}

/// Takes out of `rc_changed` the keys `tolerance` keeps unchanged; returns how many.
///
/// Called after [`compare_bucket`], with its relations. A candidate is a changed key with one row
/// in the release and one current row whose content differs in the checksum alone; the
/// geometries are read only for those, and the rule is
/// `foundation_publisher_core::wkb_polygons::within_tolerance`.
///
/// # Errors
/// `DuckDB` fails.
pub fn tolerate(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    release: &str,
    main: &str,
    in_bucket: &str,
    tolerance: &GeometryTolerance,
) -> anyhow::Result<u64> {
    let latest = contract
        .current_row_latest()
        .context("a compared table keeps a newest row per key")?;
    let same = |left: &str, right: &str| {
        rule.key
            .iter()
            .map(|key| format!("{left}.{key} IS NOT DISTINCT FROM {right}.{key}"))
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    let keys = rule.key.join(", ");
    let others: Vec<&String> = rule
        .content
        .iter()
        .filter(|column| **column != tolerance.checksum)
        .collect();
    let geometry = &tolerance.geometry;
    let side = others
        .iter()
        .map(|column| format!(", {column}"))
        .collect::<Vec<_>>()
        .concat();
    let changed_in_main = format!(
        "(SELECT * FROM (SELECT * FROM {main}) g WHERE {in_bucket} AND EXISTS (SELECT 1 FROM rc_changed k WHERE {})) rc_was",
        same("k", "g")
    );
    let mut current_columns: Vec<&str> = rule.key.clone();
    current_columns.extend(others.iter().map(|column| column.as_str()));
    current_columns.push(geometry);
    let current = latest.current_rows_sql(&changed_in_main, &current_columns, "TRUE");
    let same_others = others
        .iter()
        .map(|column| format!(" AND n.{column} IS NOT DISTINCT FROM o.{column}"))
        .collect::<Vec<_>>()
        .concat();
    let mut kept: Vec<Vec<Option<String>>> = Vec::new();
    {
        // One row on each side, everything but the checksum equal: the pair to measure.
        let mut statement = stage.connection().prepare(&format!(
            "SELECT {}, n.{geometry}, o.{geometry} FROM              (SELECT {keys}{side}, {geometry} FROM {release} r               WHERE EXISTS (SELECT 1 FROM rc_changed k WHERE {})               QUALIFY count(*) OVER (PARTITION BY {keys}) = 1) n              JOIN (SELECT * FROM ({current}) QUALIFY count(*) OVER (PARTITION BY {keys}) = 1) o              ON {}{same_others}",
            rule.key
                .iter()
                .map(|key| format!("CAST(n.{key} AS VARCHAR)"))
                .collect::<Vec<_>>()
                .join(", "),
            same("k", "r"),
            same("n", "o"),
        ))?;
        let width = rule.key.len();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (new, old): (Option<Vec<u8>>, Option<Vec<u8>>) =
                (row.get(width)?, row.get(width + 1)?);
            let (Some(new), Some(old)) = (new, old) else {
                continue;
            };
            if foundation_publisher_core::wkb_polygons::within_tolerance(
                &old,
                &new,
                tolerance.metres,
            ) {
                kept.push(
                    (0..width)
                        .map(|index| row.get(index))
                        .collect::<Result<_, _>>()?,
                );
            }
        }
    }
    if kept.is_empty() {
        return Ok(0);
    }
    let columns = rule
        .key
        .iter()
        .map(|key| format!("{key} VARCHAR"))
        .collect::<Vec<_>>()
        .join(", ");
    stage
        .connection()
        .execute_batch(&format!("CREATE OR REPLACE TEMP TABLE rc_kept ({columns})"))?;
    {
        let mut appender = stage.connection().appender("rc_kept")?;
        for key in &kept {
            appender.append_row(duckdb::appender_params_from_iter(key.iter()))?;
        }
        appender.flush()?;
    }
    stage.connection().execute_batch(&format!(
        "DELETE FROM rc_changed k WHERE EXISTS (SELECT 1 FROM rc_kept t WHERE {})",
        rule.key
            .iter()
            .map(|key| format!("t.{key} IS NOT DISTINCT FROM CAST(k.{key} AS VARCHAR)"))
            .collect::<Vec<_>>()
            .join(" AND ")
    ))?;
    Ok(u64::try_from(kept.len())?)
}

/// An edition column as the text an edition is recorded and compared by.
///
/// A text edition is itself; an instant is UTC `yyyy-MM-dd HH:mm:ss` (what the Spark compare
/// recorded: its cast of a timestamp to a string).
///
/// # Errors
/// The table has no such column.
pub fn edition_text(contract: &LakehouseTableContract, column: &str) -> anyhow::Result<String> {
    let kind = contract
        .columns
        .iter()
        .find(|declared| declared.name == column)
        .map(|declared| declared.logical_type)
        .with_context(|| format!("{} has no column {column}", contract.table_name))?;
    Ok(if kind == "timestamp" {
        format!("strftime(make_timestamp(epoch_us({column})), '%Y-%m-%d %H:%M:%S')")
    } else {
        format!("CAST({column} AS VARCHAR)")
    })
}

/// The bounds of the contract's `ordinary_land_pnu_null_share <= <ceiling> and increase <= <rise>`
/// gate, when it declares one.
fn pnu_null_share_bounds(contract: &LakehouseTableContract) -> anyhow::Result<Option<(f64, f64)>> {
    const GATE: &str = "ordinary_land_pnu_null_share";
    let Some(gate) = contract
        .quality_gates
        .iter()
        .find(|gate| gate.trim().starts_with(GATE))
    else {
        return Ok(None);
    };
    let bound = |text: &str| {
        text.trim()
            .strip_prefix("<=")
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|value| (0.0..=1.0).contains(value))
    };
    gate.trim()
        .strip_prefix(GATE)
        .and_then(|rest| rest.split_once(" and increase"))
        .and_then(|(ceiling, rise)| Some((bound(ceiling)?, bound(rise)?)))
        .map(Some)
        .with_context(|| format!("{}: cannot read the gate {gate:?}", contract.table_name))
}

/// Refuses a release whose ordinary-land PNU null share breaks the contract's gate.
///
/// It was `pnu_null_share_guard.py`: a hub register parcel key whose 11th character is `0` is ordinary
/// land, which always has a PNU, so a null there is a derivation that lost the parcel (2026-09-27:
/// 916,461 rows of one 시도). The share has a ceiling, judged on the release alone, and a bound on
/// its rise over the table's current rows (`main`; `None` for a table with no snapshot). Returns
/// the outcome as JSON, `None` when the table declares no gate.
///
/// # Errors
/// Either bound is broken, the gate cannot be read, or `DuckDB` fails.
pub fn check_pnu_null_share(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    release: &str,
    main: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let Some((ceiling, rise)) = pnu_null_share_bounds(contract)? else {
        return Ok(None);
    };
    let table = contract.table_name;
    let measure = |relation: &str| -> anyhow::Result<(i64, i64)> {
        Ok(stage.connection().query_row(
            &format!(
                "SELECT count(*) FILTER (WHERE substr(register_parcel_key, 11, 1) = '0'),                  count(*) FILTER (WHERE substr(register_parcel_key, 11, 1) = '0' AND pnu IS NULL)                  FROM {relation}"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    #[allow(clippy::cast_precision_loss)]
    let share = |(rows, nulls): (i64, i64)| {
        if rows == 0 {
            0.0
        } else {
            nulls as f64 / rows as f64
        }
    };
    let candidate = measure(release)?;
    ensure!(
        share(candidate) <= ceiling,
        "refusing the release of {table}: its ordinary-land PNU null share is {:.6} ({}/{}), above the contract ceiling {ceiling}; a derivation lost parcels",
        share(candidate),
        candidate.1,
        candidate.0
    );
    let baseline = match (main, contract.current_row_latest()) {
        (Some(main), Some(latest)) => Some(measure(&format!(
            "({})",
            latest.current_rows_sql(main, &["register_parcel_key", "pnu"], "TRUE")
        ))?),
        _ => None,
    };
    let mut outcome = serde_json::json!({
        "table": table, "ceiling": ceiling, "tolerance": rise,
        "candidate_rows": candidate.0, "candidate_nulls": candidate.1, "candidate_share": share(candidate),
        "outcome": "no_baseline",
    });
    if let Some(baseline) = baseline.filter(|baseline| baseline.0 > 0) {
        let increase = share(candidate) - share(baseline);
        ensure!(
            increase <= rise,
            "refusing the release of {table}: its ordinary-land PNU null share rises from {:.6} ({}/{}) to {:.6} ({}/{}), more than the contract tolerance {rise}; a derivation lost parcels",
            share(baseline),
            baseline.1,
            baseline.0,
            share(candidate),
            candidate.1,
            candidate.0
        );
        outcome["baseline_rows"] = baseline.0.into();
        outcome["baseline_nulls"] = baseline.1.into();
        outcome["baseline_share"] = share(baseline).into();
        outcome["increase"] = increase.into();
        outcome["outcome"] = "within_bounds".into();
    }
    Ok(Some(outcome.to_string()))
}

/// A handoff column read as text and cast to the table's type: what the Spark load's
/// `cast_handoff_frame` did (an instant is `yyyy-MM-ddTHH:mm:ssZ`, a binary column lowercase hex).
fn typed(name: &str, logical_type: &str) -> anyhow::Result<String> {
    Ok(match logical_type {
        // A list of text is read as one (`read_type`): a JSON array, its nulls kept.
        "string" | "array<string>" => name.to_owned(),
        // No time zone database is loaded in the stage (no ICU): the instant is UTC text, read
        // as a plain timestamp and counted to the second. Any other form is refused.
        // A handoff already on R2 is read again by a retry, and the HUB exports wrote a fraction
        // and `+00:00` until 2026-11-21: both are the same UTC instant, read to the second.
        "timestamp" => format!(
            "CASE WHEN {name} IS NULL THEN NULL              WHEN regexp_full_match({name}, '[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}T[0-9]{{2}}:[0-9]{{2}}:[0-9]{{2}}([.][0-9]+)?(Z|[+]00:00)')              THEN to_timestamp(epoch_us(CAST(replace(substr({name}, 1, 19), 'T', ' ') AS TIMESTAMP)) // 1000000)              ELSE error('{name} is not an instant like 2099-01-01T00:00:00Z: ' || {name}) END AS {name}"
        ),
        "date" => format!("CAST({name} AS DATE) AS {name}"),
        "int" => format!("CAST({name} AS INTEGER) AS {name}"),
        "long" => format!("CAST({name} AS BIGINT) AS {name}"),
        "double" => format!("CAST({name} AS DOUBLE) AS {name}"),
        "boolean" => format!("CAST({name} AS BOOLEAN) AS {name}"),
        "binary" => format!("from_hex({name}) AS {name}"),
        decimal if decimal.starts_with("decimal(") => {
            format!("CAST({name} AS {decimal}) AS {name}")
        }
        other => bail!("a handoff column of type {other} has no reader"),
    })
}

/// Whether a handoff's name ends with `.extension`.
fn named(url: &str, extension: &str) -> bool {
    Path::new(url)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

/// A column of a Parquet handoff as the table holds it: the export wrote the table's types, and an
/// instant is taken by its microseconds, whichever of the two timestamp types the file names.
fn typed_parquet(name: &str, logical_type: &str) -> anyhow::Result<String> {
    Ok(match logical_type {
        // A binary column is the WKB of a shapefile export, written as the table holds it.
        "string" | "array<string>" | "binary" => name.to_owned(),
        "timestamp" => format!("to_timestamp(epoch_us({name}) // 1000000) AS {name}"),
        "date" => format!("CAST({name} AS DATE) AS {name}"),
        "int" => format!("CAST({name} AS INTEGER) AS {name}"),
        "long" => format!("CAST({name} AS BIGINT) AS {name}"),
        "double" => format!("CAST({name} AS DOUBLE) AS {name}"),
        "boolean" => format!("CAST({name} AS BOOLEAN) AS {name}"),
        other => bail!("a Parquet handoff column of type {other} has no reader"),
    })
}

/// The `DuckDB` type of a table column a Parquet handoff does not write (it is read as null).
fn absent_type(logical_type: &str) -> anyhow::Result<&'static str> {
    Ok(match logical_type {
        "string" => "VARCHAR",
        "array<string>" => "VARCHAR[]",
        "timestamp" => "TIMESTAMPTZ",
        "date" => "DATE",
        "int" => "INTEGER",
        "long" => "BIGINT",
        "double" => "DOUBLE",
        "boolean" => "BOOLEAN",
        other => bail!("a column of type {other} a Parquet handoff does not write has no null"),
    })
}

/// Copies a release's handoffs into one local Parquet file; returns its row count.
///
/// `urls` are JSON Lines (gzip when named `.gz`) or Parquet (`.parquet`), on R2 or local; the copy has the table's columns
/// and types. Every bucket of the compare reads this copy, never the handoffs
/// again. It is written under a temporary name and renamed, so a file at `copy` is a whole copy.
///
/// # Errors
/// A handoff column has no reader, a value does not cast, or `DuckDB` fails the read or write.
pub fn copy_release(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    urls: &[String],
    copy: &Path,
) -> anyhow::Result<u64> {
    ensure!(!urls.is_empty(), "a release has at least one handoff");
    let handoffs = urls
        .iter()
        .map(|url| literal(url))
        .collect::<Vec<_>>()
        .join(", ");
    let partial = copy.with_extension("partial");
    let source = if named(&urls[0], "parquet") {
        // An export writes the columns it derives. A column of the table it does not write (the
        // removal column, set only by a compare's marker) is null, as a JSON Lines handoff's
        // missing key is; a required one that is missing is refused. 2026-11-21: the units'
        // Parquet has no removal column, and the lane's first run here failed on it.
        let mut statement = stage
            .connection()
            .prepare(&format!(
                "DESCRIBE SELECT * FROM read_parquet([{handoffs}])"
            ))
            .with_context(|| {
                format!(
                    "DuckDB could not describe the handoff of {}",
                    contract.table_name
                )
            })?;
        let written = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
        let columns = contract
            .columns
            .iter()
            .map(|column| {
                if written.contains(column.name) {
                    return typed_parquet(column.name, column.logical_type);
                }
                ensure!(
                    !column.required,
                    "the handoff of {} lacks its required column {}",
                    contract.table_name,
                    column.name
                );
                Ok(format!(
                    "CAST(NULL AS {}) AS {}",
                    absent_type(column.logical_type)?,
                    column.name
                ))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(", ");
        format!("SELECT {columns} FROM read_parquet([{handoffs}])")
    } else {
        json_lines_relation(contract, urls)?
    };
    stage
        .connection()
        .execute_batch(&format!(
            "COPY ({source}) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            sql_path(&partial)?
        ))
        .with_context(|| {
            format!(
                "DuckDB failed to copy the release of {}",
                contract.table_name
            )
        })?;
    std::fs::rename(&partial, copy).with_context(|| format!("cannot finish {}", copy.display()))?;
    let rows: i64 = stage.connection().query_row(
        &format!("SELECT count(*) FROM read_parquet('{}')", sql_path(copy)?),
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(rows)?)
}

/// The rows of JSON Lines files (gzip when named `.gz`) as `contract`'s table holds them.
///
/// Its columns, each read as text and cast to the table's type (`typed`), a missing key a null.
///
/// The one reader of the rows an export writes as JSON: a release's JSON Lines handoffs are copied
/// with it, and an export's Parquet is its JSON Lines written by it (`json_lines_parquet`), so the
/// two forms of a handoff hold the same values.
///
/// # Errors
/// `urls` is empty, or a column of the table has no reader.
pub fn json_lines_relation(
    contract: &LakehouseTableContract,
    urls: &[String],
) -> anyhow::Result<String> {
    let first = urls
        .first()
        .context("JSON Lines are read from at least one file")?;
    let read = contract
        .columns
        .iter()
        .map(|column| {
            let read_type = if column.logical_type == "array<string>" {
                "VARCHAR[]"
            } else {
                "VARCHAR"
            };
            format!("{}: '{read_type}'", column.name)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let columns = contract
        .columns
        .iter()
        .map(|column| typed(column.name, column.logical_type))
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(", ");
    let files = urls
        .iter()
        .map(|url| literal(url))
        .collect::<Vec<_>>()
        .join(", ");
    let compression = if named(first, "gz") { "gzip" } else { "none" };
    Ok(format!(
        "SELECT {columns} FROM read_json([{files}], format = 'newline_delimited', \
         compression = '{compression}', columns = {{{read}}})"
    ))
}

/// The release's local copy as a relation.
///
/// # Errors
/// The path is not UTF-8 or holds a quote.
pub fn release_relation(copy: &Path) -> anyhow::Result<String> {
    Ok(format!("read_parquet('{}')", sql_path(copy)?))
}

/// The row checks of a release before anything of it is committed: what the
/// Spark load refused before it staged a batch. Returns the release's row count.
///
/// # Errors
/// The release holds no row, a required column holds a null, a required text column an empty
/// value, a checksum is not lowercase SHA-256 hex, a normalization status is outside its domain,
/// the rows are not all of `source_snapshot_id`, or their count is not `expected_rows`.
pub fn check_release(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    release: &str,
    source_snapshot_id: &str,
    expected_rows: Option<u64>,
) -> anyhow::Result<u64> {
    let table = contract.table_name;
    let mut checks: Vec<(String, String)> = Vec::new();
    for column in contract.columns.iter().filter(|column| column.required) {
        checks.push((
            format!("{} must not be null", column.name),
            format!("{} IS NULL", column.name),
        ));
        if column.logical_type == "string" {
            checks.push((
                format!("{} must not be empty", column.name),
                format!("length({}) = 0", column.name),
            ));
        }
    }
    let names = column_names(contract);
    if names.contains(&"row_checksum_sha256") {
        checks.push((
            "row_checksum_sha256 must be lowercase sha256 hex".to_owned(),
            "NOT regexp_full_match(row_checksum_sha256, '[0-9a-f]{64}')".to_owned(),
        ));
    }
    if names.contains(&"normalization_status") {
        checks.push((
            "normalization_status is outside the allowed domain".to_owned(),
            "normalization_status NOT IN ('accepted', 'proposal_required')".to_owned(),
        ));
    }
    if names.contains(&"source_snapshot_id") {
        checks.push((
            format!("every row is of the release {source_snapshot_id}"),
            format!(
                "source_snapshot_id IS DISTINCT FROM {}",
                literal(source_snapshot_id)
            ),
        ));
    }
    let counts = checks
        .iter()
        .map(|(_, violated)| format!("count(*) FILTER ({violated})"))
        .collect::<Vec<_>>()
        .join(", ");
    let separator = if counts.is_empty() { "" } else { ", " };
    let mut statement = stage
        .connection()
        .prepare(&format!(
            "SELECT count(*){separator}{counts} FROM {release}"
        ))
        .with_context(|| format!("DuckDB could not check the release of {table}"))?;
    let found: Vec<i64> = statement
        .query_row([], |row| {
            (0..=checks.len())
                .map(|index| row.get::<_, i64>(index))
                .collect()
        })
        .with_context(|| format!("DuckDB failed to check the release of {table}"))?;
    let rows = u64::try_from(found[0])?;
    ensure!(
        rows > 0,
        "the release of {table} holds no row: every key would read as removed"
    );
    for ((rule, _), violations) in checks.iter().zip(&found[1..]) {
        ensure!(*violations == 0, "{table}: {rule}. count={violations}");
    }
    if let Some(expected) = expected_rows {
        ensure!(
            rows == expected,
            "expected {expected} rows of {table}, found {rows}"
        );
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;
