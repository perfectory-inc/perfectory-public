//! What the scheduled parcel lineage derivation derives, and what it already holds.
//!
//! Every consecutive pair of the parcel editions the source contract holds, one derivation per
//! sido group, each derived once (root ADR-0113 §1, ADR-0148). It was the Spark job
//! `parcel_lineage_scheduled.py`; the rules of one derivation are `parcel_lineage_stage`.
//!
//! A prefix both editions hold is its own group; the prefixes only one edition holds (a sido
//! renumbered or merged, 29+46 -> 12) form one group, because their parcels pair only with each
//! other. A group is held when the latest run marker of its later sido (`silver.parcel_lineage_run`,
//! written after the run's rows) names the rules version, unless official evidence changed after
//! that run: a 동 pair of the group was withdrawn, or the number change history gained a record dated in its
//! window (root ADR-0329 §3 and its revision 2026-11-25). Then that group alone is derived again.
//! A group derived before markers were kept is marked with its newest run ([`seed_markers`]).
//!
//! A group is derived with the link methods that reach it ([`methods_reaching`]), and its rows name
//! them with their versions: a change to one method in the contract derives again only the groups
//! that method reaches (root ADR-0645, 2026-12-09 addendum).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use duckdb::types::{TimeUnit, ValueRef};

use crate::{
    duckdb_parquet_stage::{DuckDbParquetStage, LAKEHOUSE_CATALOG},
    parcel_lineage_stage::{
        in_sido, is_plain, run_markers, LineageGroup, LineagePins, LinkMethod, LINEAGE_RUN_TABLE,
        LINEAGE_TABLE,
    },
};

/// The tables a pair's inputs are pinned on, as the pins name them.
pub const BOUNDARIES_TABLE: &str = "silver.parcel_boundary";
/// The code change table.
pub const CODE_CHANGE_TABLE: &str = "silver.legal_dong_code_change";
/// The relation lines of the land movement history (root ADR-0645 §2).
pub const RELATION_TABLE: &str = lakehouse_domain::SILVER_LAND_TRANSFER_RELATION.table_name;
/// The provider's official old -> new PNU records (`VWorld` 30527).
pub const NUMBER_CHANGE_TABLE: &str = "silver.parcel_number_change_history";

/// One edition of the source contract, as the lineage reads it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edition {
    /// Its name, `YYYYMM`.
    pub name: String,
    /// `silver.parcel_boundary.source_snapshot_id` of its rows.
    pub snapshot_id: String,
    /// The first day of its provider base month, `YYYY-MM-DD`.
    pub date: String,
}

/// Each edition `contract` holds with the one after it, oldest first.
///
/// `contract` is the source contract as its readers read it, with the editions the collector
/// accepted laid over it (`vworld_parcel_editions::with_accepted`, root ADR-0635).
///
/// # Errors
/// Returns an error when the contract names no prefix or editions, or an edition is not named
/// `YYYYMM`.
pub fn edition_pairs(contract: &serde_json::Value) -> anyhow::Result<Vec<(Edition, Edition)>> {
    let prefix = contract["snapshot_id_prefix"]
        .as_str()
        .context("parcel source contract must name its snapshot_id_prefix")?;
    let mut names = contract["editions"]
        .as_object()
        .context("parcel source contract must hold its editions")?
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    names.sort();
    let editions = names
        .into_iter()
        .map(|name| {
            ensure!(
                name.len() == 6
                    && name.bytes().all(|byte| byte.is_ascii_digit())
                    && matches!(
                        &name[4..],
                        "01" | "02"
                            | "03"
                            | "04"
                            | "05"
                            | "06"
                            | "07"
                            | "08"
                            | "09"
                            | "10"
                            | "11"
                            | "12"
                    ),
                "edition {name:?} is not YYYYMM"
            );
            Ok(Edition {
                snapshot_id: format!("{prefix}{name}"),
                date: format!("{}-{}-01", &name[..4], &name[4..]),
                name,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(editions
        .iter()
        .cloned()
        .zip(editions.iter().skip(1).cloned())
        .collect())
}

/// The later edition is in the source contract but not yet in `silver.parcel_boundary`.
///
/// An edition enters the contract first and is loaded into Silver after; until then its pair
/// waits. It is not a partial load, and failing the unit every day for it would page for a step
/// that is simply next.
#[must_use]
pub fn awaits_load(before: &BTreeSet<String>, after: &BTreeSet<String>) -> bool {
    !before.is_empty() && after.is_empty()
}

/// `(from prefixes, to prefixes)` per derivation: the renumbered prefixes together first, then
/// each shared prefix alone.
///
/// First, because a reorganized region is what the lineage exists for and its group is the
/// largest: a run cut short by the deadline still derives it.
///
/// # Errors
/// Refuses an edition with no parcels, and prefixes one edition holds with no counterpart in the
/// other: a sido that vanished with nothing new is a partial load, not a reorganization.
pub fn sido_groups(
    before: &BTreeSet<String>,
    after: &BTreeSet<String>,
) -> anyhow::Result<Vec<(Vec<String>, Vec<String>)>> {
    ensure!(
        !before.is_empty() && !after.is_empty(),
        "an edition holds no parcels: before={before:?} after={after:?}"
    );
    let gone = before.difference(after).cloned().collect::<Vec<_>>();
    let new = after.difference(before).cloned().collect::<Vec<_>>();
    if gone.is_empty() != new.is_empty() {
        bail!("sido prefixes held by one edition only, with no counterpart: gone={gone:?} new={new:?}");
    }
    let mut groups = Vec::new();
    if !gone.is_empty() {
        groups.push((gone, new));
    }
    groups.extend(
        before
            .intersection(after)
            .map(|prefix| (vec![prefix.clone()], vec![prefix.clone()])),
    );
    Ok(groups)
}

/// The sido prefixes of the parcels edition `snapshot_id` holds in the pinned boundaries.
///
/// # Errors
/// Returns an error when the snapshot cannot be read.
pub fn sido_of_edition(
    stage: &DuckDbParquetStage,
    pins: LineagePins,
    snapshot_id: &str,
) -> anyhow::Result<BTreeSet<String>> {
    ensure!(
        !snapshot_id.is_empty()
            && snapshot_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric()
                    || matches!(byte, b'.' | b'_' | b':' | b'-')),
        "an edition's snapshot id has characters a snapshot id does not use"
    );
    stage
        .connection()
        .prepare(&format!(
            "SELECT DISTINCT substr(pnu, 1, 2) FROM {} \
             WHERE source_snapshot_id = '{snapshot_id}' AND pnu IS NOT NULL",
            crate::duckdb_parquet_stage::table_at(BOUNDARIES_TABLE, pins.boundaries)?
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()
        .context("DuckDB failed to read an edition's sido prefixes")
}

/// When the last 동 pair of the group was withdrawn by official evidence, to the whole second.
///
/// The newest `recorded_at_utc` of a `supersession` row of the pinned code change table whose old
/// code lies in `from_sido`, or `None`.
///
/// # Errors
/// Returns an error when the snapshot cannot be read.
pub fn superseded_since(
    stage: &DuckDbParquetStage,
    pins: LineagePins,
    from_sido: &[String],
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let sql = format!(
        "SELECT max(recorded_at_utc) FROM {} \
         WHERE kind = 'supersession' AND {}",
        crate::duckdb_parquet_stage::table_at(CODE_CHANGE_TABLE, pins.code_changes)?,
        in_sido("old_code", from_sido)?
    );
    newest(stage, &sql, "recorded_at_utc")
}

/// When the number change history last gained a record that may be a link of the group.
///
/// To the whole second: the newest `ingested_at_utc` of a lot-level, dated, unquarantined row of
/// the pinned table whose old PNU lies in the group's earlier sido and whose date lies in its
/// window (from the start of the history for the earliest pair), or `None`. The provider publishes a
/// renumber months late, after its group was derived (root ADR-0329 §3, revision 2026-11-25).
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or the snapshot cannot be read.
pub fn number_changes_since(
    stage: &DuckDbParquetStage,
    pins: LineagePins,
    group: &LineageGroup,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    for date in [&group.from_date, &group.to_date] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .with_context(|| format!("{date:?} must be YYYY-MM-DD"))?;
    }
    let since = if group.from_start {
        String::new()
    } else {
        format!("AND changed_on >= DATE '{}' ", group.from_date)
    };
    let sql = format!(
        "SELECT max(ingested_at_utc) FROM {} \
         WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' \
         {since}AND changed_on < DATE '{}' AND {}",
        crate::duckdb_parquet_stage::table_at(NUMBER_CHANGE_TABLE, pins.number_changes)?,
        group.to_date,
        in_sido("old_pnu", &group.from_sido)?
    );
    newest(stage, &sql, "ingested_at_utc")
}

/// When a relation build last changed a line that may be a link of the group, to the whole second.
///
/// The newest `ingested_at_utc` of a row of the pinned relation lines, a removal marker included,
/// under the group's sido and dated in its window (from the start of the history for the earliest
/// pair), or `None`. A new history edition adds and withdraws lines of months already derived.
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or the snapshot cannot be read.
pub fn relations_since(
    stage: &DuckDbParquetStage,
    pins: LineagePins,
    group: &LineageGroup,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    for date in [&group.from_date, &group.to_date] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .with_context(|| format!("{date:?} must be YYYY-MM-DD"))?;
    }
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    let since = if group.from_start {
        String::new()
    } else {
        format!("AND moved_at >= '{}' ", group.from_date)
    };
    let sql = format!(
        "SELECT max(ingested_at_utc) FROM {} WHERE moved_at IS NOT NULL {since}AND moved_at < '{}' AND {}",
        crate::duckdb_parquet_stage::table_at(RELATION_TABLE, pins.relations)?,
        group.to_date,
        in_sido("pnu", &all_sido)?
    );
    newest(stage, &sql, "ingested_at_utc")
}

/// The tables the link methods read, each as a query names it.
#[derive(Clone, Copy, Debug)]
pub struct MethodSources<'a> {
    /// The code change table's rows.
    pub code_changes: &'a str,
    /// The relation lines' rows, every version of each.
    pub relations: &'a str,
    /// The number change history's rows.
    pub number_changes: &'a str,
}

/// The methods of `methods` that reach the group, in their order: the ones its derivation depends on.
///
/// A method reaches the group when its source holds a record of its kind under a sido of the group,
/// dated in the window: a 동 pair (an official parcel-history pair also before the window, which
/// carries the lots the provider kept under the old number), the new parcel's relation line, a 30527
/// parcel record whose old parcel lies in the earlier sido. Each reads more than `derive.sql` reads
/// for the method, never less, so a method that does not reach the group changes none of its rows.
/// The group is derived with these methods alone and its rows name them with their versions
/// (`parcel_lineage_stage::rules_version`): a change to one method derives again only the groups it
/// reaches (root ADR-0645, 2026-12-09 addendum). The boundaries are not read.
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or a snapshot cannot be read.
pub fn methods_reaching(
    stage: &DuckDbParquetStage,
    pins: LineagePins,
    group: &LineageGroup,
    methods: &[LinkMethod],
) -> anyhow::Result<Vec<LinkMethod>> {
    let connection = stage.connection();
    let relations = crate::duckdb_parquet_stage::with_contract_columns(
        connection,
        &lakehouse_domain::SILVER_LAND_TRANSFER_RELATION,
        &crate::duckdb_parquet_stage::table_at(RELATION_TABLE, pins.relations)?,
    )?;
    let code_changes = crate::duckdb_parquet_stage::table_at(CODE_CHANGE_TABLE, pins.code_changes)?;
    let number_changes =
        crate::duckdb_parquet_stage::table_at(NUMBER_CHANGE_TABLE, pins.number_changes)?;
    methods_reaching_in(
        connection,
        MethodSources {
            code_changes: &code_changes,
            relations: &relations,
            number_changes: &number_changes,
        },
        group,
        methods,
    )
}

/// [`methods_reaching`] over `sources`.
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or a source cannot be read.
pub fn methods_reaching_in(
    connection: &duckdb::Connection,
    sources: MethodSources<'_>,
    group: &LineageGroup,
    methods: &[LinkMethod],
) -> anyhow::Result<Vec<LinkMethod>> {
    for date in [&group.from_date, &group.to_date] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .with_context(|| format!("{date:?} must be YYYY-MM-DD"))?;
    }
    let (from, to) = (&group.from_date, &group.to_date);
    let (from_day, to_day) = (from.replace('-', ""), to.replace('-', ""));
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    let (line_since, record_since) = if group.from_start {
        (String::new(), String::new())
    } else {
        (
            format!("AND moved_at >= '{from}' "),
            format!("AND changed_on >= DATE '{from}' "),
        )
    };
    // The rows each method reads in `derive.sql`, less its other conditions.
    let sql = format!(
        "SELECT CASE WHEN starts_with(source, 'official:') THEN 'code_change_official' \
                     WHEN starts_with(source, 'derived:code-go-kr:date+name:') THEN 'code_change_by_name' END \
         FROM {code_changes} \
         WHERE kind = 'pair' AND level IN ('eupmyeondong', 'ri') AND old_code <> new_code \
           AND replace(effective_date, '-', '') <> '' AND replace(effective_date, '-', '') <= '{to_day}' \
           AND (replace(effective_date, '-', '') >= '{from_day}' OR source = 'official:parcel-history') \
           AND ({old_code} OR {new_code}) \
         UNION \
         SELECT CASE relation_kind WHEN 'jibun_change_from' THEN 'jibun_change' ELSE 'registration_conversion' END \
         FROM {relations} \
         WHERE relation_kind IN ('jibun_change_from', 'registration_conversion_from') \
           AND parse_status = 'parsed' AND coalesce(related_pnu, '') <> '' \
           {line_since}AND coalesce(moved_at, '') < '{to}' AND {pnu} \
         UNION \
         SELECT 'parcel_number_change' FROM {number_changes} \
         WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' \
           {record_since}AND changed_on < DATE '{to}' AND {old_pnu}",
        code_changes = sources.code_changes,
        relations = sources.relations,
        number_changes = sources.number_changes,
        old_code = in_sido("old_code", &all_sido)?,
        new_code = in_sido("new_code", &all_sido)?,
        pnu = in_sido("pnu", &all_sido)?,
        old_pnu = in_sido("old_pnu", &group.from_sido)?,
    );
    let reached = connection
        .prepare(&sql)?
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<BTreeSet<_>, _>>()
        .context("DuckDB failed to read which link methods reach the group")?;
    Ok(methods
        .iter()
        .filter(|method| reached.contains(&Some(method.name.clone())))
        .cloned()
        .collect())
}

/// The one timestamp the aggregate `sql` returns, to the whole second, or `None`.
fn newest(
    stage: &DuckDbParquetStage,
    sql: &str,
    column: &str,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let connection = stage.connection();
    let mut statement = connection.prepare(sql)?;
    let mut rows = statement.query([])?;
    let row = rows.next()?.context("an aggregate returns one row")?;
    let microseconds = match row.get_ref(0)? {
        ValueRef::Null => return Ok(None),
        ValueRef::Timestamp(TimeUnit::Second, value) => value.checked_mul(1_000_000),
        ValueRef::Timestamp(TimeUnit::Millisecond, value) => value.checked_mul(1_000),
        ValueRef::Timestamp(TimeUnit::Microsecond, value) => Some(value),
        ValueRef::Timestamp(TimeUnit::Nanosecond, value) => Some(value / 1_000),
        other => bail!("{column} is not a timestamp: {:?}", other.data_type()),
    }
    .with_context(|| format!("{column} is out of range"))?;
    DateTime::from_timestamp(microseconds.div_euclid(1_000_000), 0)
        .map(Some)
        .with_context(|| format!("{column} is out of range"))
}

/// Refuses a rules version or an edition's snapshot id with characters the job does not use.
fn checked(group: &LineageGroup, rules: &str) -> anyhow::Result<()> {
    ensure!(
        !rules.is_empty()
            && rules.bytes().all(|byte| byte.is_ascii_alphanumeric()
                || matches!(byte, b'.' | b'_' | b'-' | b'+' | b',')),
        "{rules:?} is not a rules version"
    );
    for text in [&group.from_snapshot_id, &group.to_snapshot_id] {
        ensure!(
            !text.is_empty()
                && text.bytes().all(|byte| byte.is_ascii_alphanumeric()
                    || matches!(byte, b'.' | b'_' | b':' | b'-')),
            "an edition's snapshot id has characters a snapshot id does not use"
        );
    }
    Ok(())
}

/// Whether `silver.parcel_lineage` already holds the group under `rules`.
///
/// That is: the latest run marker of each sido of its later edition (`parcel_lineage_run`, written
/// after the run's rows) names `rules`, the rules version of the methods that reach it
/// ([`methods_reaching`]), and was written at or after `since` when official evidence of the
/// group changed. A group never derived holds nothing.
///
/// # Errors
/// Returns an error when the table cannot be read or `rules` is not a rules version.
pub fn is_held(
    stage: &DuckDbParquetStage,
    group: &LineageGroup,
    rules: &str,
    since: Option<DateTime<Utc>>,
) -> anyhow::Result<bool> {
    checked(group, rules)?;
    let after = since.map_or_else(String::new, |since| {
        format!("AND marked_at >= to_timestamp({}) ", since.timestamp())
    });
    let sidos = group.to_sido.iter().collect::<BTreeSet<_>>().len();
    let current: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM (SELECT sido, arg_max(rules_version, derived_at_utc) AS rules, \
               max(derived_at_utc) AS marked_at FROM {LAKEHOUSE_CATALOG}.{LINEAGE_RUN_TABLE} \
             WHERE from_snapshot_id = '{}' AND to_snapshot_id = '{}' AND {} GROUP BY sido) \
             WHERE rules = '{rules}' {after}",
            group.from_snapshot_id,
            group.to_snapshot_id,
            in_sido("sido", &group.to_sido)?
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(current)? == sidos)
}

/// The markers of the run that derived the group under `rules` before run markers were kept.
///
/// A group derived before [`LINEAGE_RUN_TABLE`] existed has rows and no marker. Its newest run
/// under `rules` (at or after `since`, as [`is_held`] reads it) is whole: the lane appends a
/// group's rows in one Iceberg commit (root ADR-0560), and that commit covers every sido of the
/// group, so a sido the run left with no row holds none. Marking that run holds a group the rules
/// have not moved instead of deriving it again (root ADR-0645, 2026-12-09 addendum). None when a
/// sido of the group has a marker already, or no run under `rules` made a row in it: that group is
/// derived. The stewards' rows are no run's.
///
/// # Errors
/// Returns an error when a table cannot be read or a name is not one the job uses.
pub fn seed_markers(
    stage: &DuckDbParquetStage,
    group: &LineageGroup,
    rules: &str,
    since: Option<DateTime<Utc>>,
) -> anyhow::Result<Option<(String, String)>> {
    checked(group, rules)?;
    let pair = format!(
        "from_snapshot_id = '{}' AND to_snapshot_id = '{}'",
        group.from_snapshot_id, group.to_snapshot_id
    );
    let connection = stage.connection();
    let marked: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM {LAKEHOUSE_CATALOG}.{LINEAGE_RUN_TABLE} WHERE {pair} AND {}",
            in_sido("sido", &group.to_sido)?
        ),
        [],
        |row| row.get(0),
    )?;
    if marked > 0 {
        return Ok(None);
    }
    let after = since.map_or_else(String::new, |since| {
        format!("AND derived_at_utc >= to_timestamp({}) ", since.timestamp())
    });
    let derived = "coalesce(evidence_kind, '') <> 'steward' AND derivation_run_id IS NOT NULL";
    let newest_run = format!(
        "FROM {LAKEHOUSE_CATALOG}.{LINEAGE_TABLE} WHERE {pair} AND rules_version = '{rules}' {after}\
         AND {derived} AND {}",
        in_sido("successor_pnu", &group.to_sido)?
    );
    let Some(derived_at) = newest(
        stage,
        &format!("SELECT max(derived_at_utc) {newest_run}"),
        "derived_at_utc",
    )?
    else {
        return Ok(None);
    };
    let run_id: String = connection.query_row(
        &format!("SELECT arg_max(derivation_run_id, derived_at_utc) {newest_run}"),
        [],
        |row| row.get(0),
    )?;
    ensure!(is_plain(&run_id), "{run_id:?} is not a run id");
    let mut rows_by_sido = group
        .to_sido
        .iter()
        .map(|sido| (sido.clone(), 0_u64))
        .collect::<BTreeMap<_, _>>();
    let mut counts = connection.prepare(&format!(
        "SELECT substr(successor_pnu, 1, 2), count(*) FROM {LAKEHOUSE_CATALOG}.{LINEAGE_TABLE} \
         WHERE {pair} AND derivation_run_id = '{run_id}' AND {derived} GROUP BY 1"
    ))?;
    for count in counts.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })? {
        let (sido, rows) = count?;
        if let Some(slot) = rows_by_sido.get_mut(&sido) {
            *slot = u64::try_from(rows)?;
        }
    }
    run_markers(group, &run_id, rules, derived_at, &rows_by_sido).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::parcel_lineage_stage::{rules_version, MethodKind};

    fn set(prefixes: &[&str]) -> BTreeSet<String> {
        prefixes.iter().map(|&prefix| prefix.to_owned()).collect()
    }

    fn every_method() -> Vec<LinkMethod> {
        [
            ("code_change_official", MethodKind::Official),
            ("registration_conversion", MethodKind::Official),
            ("jibun_change", MethodKind::Official),
            ("parcel_number_change", MethodKind::Official),
            ("code_change_by_name", MethodKind::Inferred),
        ]
        .into_iter()
        .map(|(name, kind)| LinkMethod {
            name: name.to_owned(),
            kind,
            version: 1,
        })
        .collect()
    }

    fn window(from: &str, to: &str, from_start: bool) -> LineageGroup {
        LineageGroup {
            from_snapshot_id: format!("synthetic__parcel-{from}"),
            to_snapshot_id: format!("synthetic__parcel-{to}"),
            from_date: format!("{}-{}-01", &from[..4], &from[4..]),
            to_date: format!("{}-{}-01", &to[..4], &to[4..]),
            from_sido: vec!["99".to_owned()],
            to_sido: vec!["99".to_owned()],
            from_start,
        }
    }

    #[test]
    fn dropping_a_method_derives_again_only_the_groups_it_reaches() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        stage.connection().execute_batch(
            "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
                                        effective_date VARCHAR, source VARCHAR); \
             INSERT INTO code_changes VALUES ('pair', '9999920100', '9999930100', 'eupmyeondong', \
                                              '2099-08-01', 'derived:code-go-kr:date+name:synthetic'); \
             CREATE TABLE relations (pnu VARCHAR, relation_kind VARCHAR, related_pnu VARCHAR, \
                                     parse_status VARCHAR, moved_at VARCHAR); \
             INSERT INTO relations VALUES \
               ('9999920100100020000', 'jibun_change_from', '9999920100100010000', 'parsed', '2099-07-15'), \
               ('9999920100100040000', 'registration_conversion_from', '9999920100200030000', 'parsed', \
                '2099-10-02'); \
             CREATE TABLE number_changes (old_pnu VARCHAR, is_dong_level BOOLEAN, quarantine_reason VARCHAR, \
                                          changed_on DATE); \
             ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.silver; \
             CREATE TABLE lakehouse.silver.parcel_lineage_run (from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, \
               sido VARCHAR, rules_version VARCHAR, derivation_run_id VARCHAR, row_count BIGINT, \
               derived_at_utc TIMESTAMPTZ, marker_id VARCHAR);",
        )?;
        let sources = MethodSources {
            code_changes: "code_changes",
            relations: "relations",
            number_changes: "number_changes",
        };
        // The earliest pair holds a number change line and a 동 pair by name, the next a conversion.
        let groups = [
            window("209906", "209909", true),
            window("209909", "209912", false),
        ];
        let rules = |group: &LineageGroup, methods: &[LinkMethod]| -> anyhow::Result<String> {
            Ok(rules_version(&methods_reaching_in(
                stage.connection(),
                sources,
                group,
                methods,
            )?))
        };
        // A derivation's marker, as the lane writes it after the run's rows.
        let start = Utc::now();
        let mark =
            |group: &LineageGroup, rules: &str, rows: u64, minute: i64| -> anyhow::Result<()> {
                let (_, query) = run_markers(
                    group,
                    "parcel-lineage-synthetic",
                    rules,
                    start + chrono::Duration::minutes(minute),
                    &BTreeMap::from([("99".to_owned(), rows)]),
                )?;
                stage.connection().execute_batch(&format!(
                    "INSERT INTO lakehouse.silver.parcel_lineage_run {query}"
                ))?;
                Ok(())
            };
        for group in &groups {
            mark(group, &rules(group, &every_method())?, 1, 0)?;
        }
        assert_eq!(
            [
                rules(&groups[0], &every_method())?,
                rules(&groups[1], &every_method())?
            ],
            [
                "parcel-lineage.v3+jibun_change.1,code_change_by_name.1",
                "parcel-lineage.v3+registration_conversion.1"
            ]
        );
        let derived_again = |methods: &[LinkMethod]| -> anyhow::Result<Vec<bool>> {
            groups
                .iter()
                .map(|group| Ok(!is_held(&stage, group, &rules(group, methods)?, None)?))
                .collect()
        };
        let without = |name: &str| -> Vec<LinkMethod> {
            every_method()
                .into_iter()
                .filter(|method| method.name != name)
                .collect()
        };
        assert_eq!(derived_again(&every_method())?, [false, false]);
        assert_eq!(derived_again(&without("jibun_change"))?, [true, false]);
        assert_eq!(
            derived_again(&without("code_change_by_name"))?,
            [true, false]
        );
        assert_eq!(
            derived_again(&without("registration_conversion"))?,
            [false, true]
        );
        // A method that reaches neither group changes neither, and a new version of one is a change.
        assert_eq!(
            derived_again(&without("parcel_number_change"))?,
            [false, false]
        );
        let mut newer = every_method();
        newer[1].version = 2;
        assert_eq!(derived_again(&newer)?, [false, true]);
        // The only method of the later group off: it is marked with no row, and then held.
        let off = without("registration_conversion");
        assert_eq!(rules(&groups[1], &off)?, "parcel-lineage.v3");
        mark(&groups[1], &rules(&groups[1], &off)?, 0, 1)?;
        assert_eq!(derived_again(&off)?, [false, false]);
        assert_eq!(derived_again(&every_method())?, [false, true]);
        Ok(())
    }

    #[test]
    fn a_group_derived_before_run_markers_is_marked_with_its_newest_run() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        // Two runs of the group under one rules version, the later with one row in sido 99 and none
        // in 98, and a steward's row after both.
        stage.connection().execute_batch(
            "ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.silver; \
             CREATE TABLE lakehouse.silver.parcel_lineage_run (from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, \
               sido VARCHAR, rules_version VARCHAR, derivation_run_id VARCHAR, row_count BIGINT, \
               derived_at_utc TIMESTAMPTZ, marker_id VARCHAR); \
             CREATE TABLE lakehouse.silver.parcel_lineage (from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, \
               successor_pnu VARCHAR, rules_version VARCHAR, derivation_run_id VARCHAR, evidence_kind VARCHAR, \
               derived_at_utc TIMESTAMPTZ); \
             INSERT INTO lakehouse.silver.parcel_lineage \
             SELECT 'synthetic__parcel-209906', 'synthetic__parcel-209909', pnu, \
                    'parcel-lineage.v3+jibun_change.1', run_id, kind, to_timestamp(secs) \
             FROM (VALUES ('9999920100100010000', 'run-old', 'land_transfer', 4102444800), \
                          ('9999920100100020000', 'run-old', 'land_transfer', 4102444800), \
                          ('9999920100100020000', 'run-new', 'land_transfer', 4102448400), \
                          ('9999920100100030000', 'steward-1', 'steward', 4102452000)) AS line(pnu, run_id, kind, secs);",
        )?;
        let mut group = window("209906", "209909", true);
        group.to_sido = vec!["98".to_owned(), "99".to_owned()];
        let rules = "parcel-lineage.v3+jibun_change.1";
        // Official evidence changed after the newest run, or the rules moved: nothing to mark.
        assert!(seed_markers(
            &stage,
            &group,
            rules,
            DateTime::from_timestamp(4_102_452_000, 0)
        )?
        .is_none());
        assert!(seed_markers(&stage, &group, "parcel-lineage.v3", None)?.is_none());
        assert!(!is_held(&stage, &group, rules, None)?);
        let Some((marker_id, query)) = seed_markers(&stage, &group, rules, None)? else {
            bail!("the newest run is not marked");
        };
        assert_eq!(marker_id, "run-new-4102448400");
        stage.connection().execute_batch(&format!(
            "INSERT INTO lakehouse.silver.parcel_lineage_run {query}"
        ))?;
        let markers = stage
            .connection()
            .prepare(
                "SELECT sido, derivation_run_id, row_count FROM lakehouse.silver.parcel_lineage_run ORDER BY sido",
            )?
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            markers,
            [
                ("98".to_owned(), "run-new".to_owned(), 0),
                ("99".to_owned(), "run-new".to_owned(), 1)
            ]
        );
        assert!(is_held(&stage, &group, rules, None)?);
        // Held when the markers were written at or after official evidence changed, not before.
        assert!(is_held(
            &stage,
            &group,
            rules,
            DateTime::from_timestamp(4_102_448_400, 0)
        )?);
        assert!(!is_held(
            &stage,
            &group,
            rules,
            DateTime::from_timestamp(4_102_448_401, 0)
        )?);
        assert!(seed_markers(&stage, &group, rules, None)?.is_none());
        Ok(())
    }

    #[test]
    fn each_edition_pairs_with_the_next_one_oldest_first() -> anyhow::Result<()> {
        let pairs = edition_pairs(&serde_json::json!(
            {"snapshot_id_prefix": "synthetic__parcel-", "editions": {"209909": {}, "209906": {}, "209912": {}}}
        ))?;
        let names = pairs
            .iter()
            .map(|(from, to)| (from.name.as_str(), to.name.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(names, [("209906", "209909"), ("209909", "209912")]);
        assert_eq!(pairs[0].0.snapshot_id, "synthetic__parcel-209906");
        assert_eq!(
            (pairs[0].0.date.as_str(), pairs[0].1.date.as_str()),
            ("2099-06-01", "2099-09-01")
        );
        assert!(edition_pairs(
            &serde_json::json!({"snapshot_id_prefix": "p-", "editions": {"209913": {}}})
        )
        .is_err());
        // The repository's own contract holds at least the pair production derived.
        assert!(!edition_pairs(&serde_json::from_str(
            crate::vworld_parcel_editions::CONTRACT_JSON
        )?)?
        .is_empty());
        Ok(())
    }

    #[test]
    fn a_shared_sido_is_its_own_group_and_the_renumbered_ones_go_together_first(
    ) -> anyhow::Result<()> {
        let groups = sido_groups(&set(&["11", "29", "46"]), &set(&["11", "12"]))?;
        assert_eq!(
            groups,
            [
                (
                    vec!["29".to_owned(), "46".to_owned()],
                    vec!["12".to_owned()]
                ),
                (vec!["11".to_owned()], vec!["11".to_owned()]),
            ]
        );
        Ok(())
    }

    #[test]
    fn an_edition_in_the_contract_but_not_loaded_yet_waits() {
        assert!(awaits_load(&set(&["11"]), &set(&[])));
        assert!(!awaits_load(&set(&["11"]), &set(&["11"])));
        assert!(!awaits_load(&set(&[]), &set(&[])));
    }

    #[test]
    fn a_sido_held_by_one_edition_without_a_counterpart_is_refused() {
        for (before, after) in [
            (set(&["11", "29"]), set(&["11"])),
            (set(&["11"]), set(&["11", "12"])),
        ] {
            let refused = sido_groups(&before, &after);
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| error.to_string().contains("no counterpart")),
                "{refused:?}"
            );
        }
        assert!(sido_groups(&set(&[]), &set(&["11"])).is_err());
    }
}
