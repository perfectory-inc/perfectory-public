//! What the scheduled parcel lineage derivation derives, and what it already holds.
//!
//! Every consecutive pair of the parcel editions the source contract holds, one derivation per
//! sido group, each derived once. It was the Spark job
//! `parcel_lineage_scheduled.py`; the rules of one derivation are `parcel_lineage_stage`.
//!
//! A prefix both editions hold is its own group; the prefixes only one edition holds (a sido
//! renumbered or merged, 29+46 -> 12) form one group, because their parcels pair only with each
//! other. A group is held when the latest run marker of its later sido (`silver.parcel_lineage_run`,
//! written after the run's rows) names the rules version, unless its evidence changed after
//! that run: a 동 pair of the group was recorded or withdrawn, a relation line of it changed, or the
//! number change history gained a record dated in its window. Then that group alone is derived again
//! ([`standing`]). The parcel registry asks the same before it issues ids over the lineage ([`owed`]).
//!
//! A group is derived with the link methods that reach it ([`methods_reaching`]), and its rows name
//! them with their versions: a change to one method in the contract derives again only the groups
//! that method reaches.

use std::collections::BTreeSet;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use duckdb::types::{TimeUnit, ValueRef};

use crate::{
    duckdb_parquet_stage::{
        table_at, with_contract_columns, DuckDbParquetStage, LAKEHOUSE_CATALOG,
    },
    parcel_lineage_stage::{
        in_sido, rules_version, LineageGroup, LineagePins, LinkMethod, LINEAGE_RUN_TABLE,
    },
    vworld_parcel_editions::valid_from_utc,
};

/// The tables a pair's inputs are pinned on, as the pins name them.
pub const BOUNDARIES_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The code change table.
pub const CODE_CHANGE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
/// The relation lines of the land movement history.
pub const RELATION_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_TRANSFER_RELATION.table_name;
/// The provider's official old -> new PNU records (`VWorld` 30527).
pub const NUMBER_CHANGE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_NUMBER_CHANGE_HISTORY.table_name;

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

impl Edition {
    /// The edition whose rows carry `snapshot_id`, which ends in its name.
    ///
    /// # Errors
    /// Returns an error when the id does not end in `-YYYYMM`.
    pub fn of_snapshot(snapshot_id: &str) -> anyhow::Result<Self> {
        let (_, name) = snapshot_id
            .rsplit_once('-')
            .with_context(|| format!("{snapshot_id} names no edition"))?;
        Ok(Self {
            name: name.to_owned(),
            snapshot_id: snapshot_id.to_owned(),
            date: valid_from_utc(name)?.format("%Y-%m-%d").to_string(),
        })
    }
}

/// Each edition `contract` holds with the one after it, oldest first.
///
/// `contract` is the source contract as its readers read it, with the editions the collector
/// accepted laid over it (`vworld_parcel_editions::with_accepted`).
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
        .iter()
        .map(|name| Edition::of_snapshot(&format!("{prefix}{name}")))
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

/// The tables a pair is derived from, each as a query names it.
#[derive(Clone, Debug)]
pub struct LineageSources {
    /// The parcel boundaries' rows.
    pub boundaries: String,
    /// The code change table's rows.
    pub code_changes: String,
    /// The relation lines' rows, every version of each.
    pub relations: String,
    /// The number change history's rows.
    pub number_changes: String,
}

impl LineageSources {
    /// The tables at `pins`.
    ///
    /// # Errors
    /// Returns an error when a table is outside the run's list or the relation lines cannot be read.
    pub fn at(stage: &DuckDbParquetStage, pins: LineagePins) -> anyhow::Result<Self> {
        let at = |table: lakehouse_domain::TableName, pin| {
            table_at(
                table.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(pin),
            )
        };
        Ok(Self {
            boundaries: at(BOUNDARIES_TABLE, pins.boundaries)?,
            code_changes: at(CODE_CHANGE_TABLE, pins.code_changes)?,
            relations: with_contract_columns(
                stage.connection(),
                &lakehouse_domain::SILVER_LAND_TRANSFER_RELATION,
                &at(RELATION_TABLE, pins.relations)?,
            )?,
            number_changes: at(NUMBER_CHANGE_TABLE, pins.number_changes)?,
        })
    }
}

/// The groups the pair `from` -> `to` is derived in ([`sido_groups`]); `None` while `to` is not
/// loaded ([`awaits_load`]).
///
/// # Errors
/// Returns an error when an edition's parcels cannot be read, or as [`sido_groups`].
pub fn pair_groups(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    from: &Edition,
    to: &Edition,
    from_start: bool,
) -> anyhow::Result<Option<Vec<LineageGroup>>> {
    let before = sido_of_edition(stage, sources, &from.snapshot_id)?;
    let after = sido_of_edition(stage, sources, &to.snapshot_id)?;
    if awaits_load(&before, &after) {
        return Ok(None);
    }
    let groups = sido_groups(&before, &after)?
        .into_iter()
        .map(|(from_sido, to_sido)| LineageGroup {
            from_snapshot_id: from.snapshot_id.clone(),
            to_snapshot_id: to.snapshot_id.clone(),
            from_date: from.date.clone(),
            to_date: to.date.clone(),
            from_sido,
            to_sido,
            from_start,
        });
    Ok(Some(groups.collect()))
}

/// The sido prefixes of the parcels edition `snapshot_id` holds.
fn sido_of_edition(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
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
            sources.boundaries
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()
        .context("DuckDB failed to read an edition's sido prefixes")
}

/// When a 동 pair of the group was last recorded or withdrawn, to the whole second.
///
/// The newest `recorded_at_utc` of a `pair` row that may carry lots of the group
/// ([`pairs_reaching`]) or of a `supersession` row whose old code lies in its earlier sido, or
/// `None`. The official record of a pair may be published after the group was derived.
fn code_changes_since(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    group: &LineageGroup,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let sql = format!(
        "SELECT max(recorded_at_utc) FROM {} \
         WHERE (kind = 'supersession' AND {}) OR ({})",
        sources.code_changes,
        in_sido("old_code", &group.from_sido)?,
        pairs_reaching(group)?
    );
    newest(stage, &sql, "recorded_at_utc")
}

/// When the number change history last gained a record that may be a link of the group.
///
/// To the whole second: the newest `ingested_at_utc` of a lot-level, dated, unquarantined row of
/// the pinned table whose old PNU lies in the group's earlier sido and whose date is before the
/// later edition, or `None`. The provider publishes a renumber months late, after its group was
/// derived, and draws one months after its record.
fn number_changes_since(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    group: &LineageGroup,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let sql = format!(
        "SELECT max(ingested_at_utc) FROM {} \
         WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' \
         AND changed_on < DATE '{}' AND {}",
        sources.number_changes,
        group.to_date,
        in_sido("old_pnu", &group.from_sido)?
    );
    newest(stage, &sql, "ingested_at_utc")
}

/// When a relation build last changed a line that may be a link of the group, to the whole second.
///
/// The newest `ingested_at_utc` of a row of the pinned relation lines, a removal marker included,
/// under the group's sido and dated before the later edition, or `None`. A new history edition adds
/// and withdraws lines of months already derived.
fn relations_since(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    group: &LineageGroup,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    let sql = format!(
        "SELECT max(ingested_at_utc) FROM {} WHERE moved_at IS NOT NULL AND moved_at < '{}' AND {}",
        sources.relations,
        group.to_date,
        in_sido("pnu", &all_sido)?
    );
    newest(stage, &sql, "ingested_at_utc")
}

/// The methods of `methods` that reach the group, in their order: the ones its derivation depends on.
///
/// A method reaches the group when its source holds a record of its kind under a sido of the group,
/// dated in the window or, for an official record, before it (the provider keeps a lot under its old
/// number for months): an official 동 pair, the new parcel's relation line, a 30527 parcel record whose old
/// parcel lies in the earlier sido. The lots of a new 동 are the two editions' own, so the method that reads
/// them reaches every group. Each reads more than `derive.sql` reads
/// for the method, never less, so a method that does not reach the group changes none of its rows.
/// The group is derived with these methods alone and its rows name them with their versions
/// (`parcel_lineage_stage::rules_version`): a change to one method derives again only the groups it
/// reaches. The boundaries are not read.
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or a source cannot be read.
fn methods_reaching(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    group: &LineageGroup,
    methods: &[LinkMethod],
) -> anyhow::Result<Vec<LinkMethod>> {
    for date in [&group.from_date, &group.to_date] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .with_context(|| format!("{date:?} must be YYYY-MM-DD"))?;
    }
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    // The rows each method reads in `derive.sql`, less its other conditions.
    let sql = format!(
        "SELECT 'code_change_by_lots' \
         UNION \
         SELECT 'code_change_official' FROM {code_changes} WHERE starts_with(source, 'official:') AND {pairs} \
         UNION \
         SELECT CASE relation_kind WHEN 'jibun_change_from' THEN 'jibun_change' ELSE 'registration_conversion' END \
         FROM {relations} \
         WHERE relation_kind IN ('jibun_change_from', 'registration_conversion_from') \
           AND parse_status = 'parsed' AND coalesce(related_pnu, '') <> '' \
           AND coalesce(moved_at, '') < '{to}' AND {pnu} \
         UNION \
         SELECT 'parcel_number_change' FROM {number_changes} \
         WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' \
           AND changed_on < DATE '{to}' AND {old_pnu}",
        code_changes = sources.code_changes,
        relations = sources.relations,
        number_changes = sources.number_changes,
        to = group.to_date,
        pairs = pairs_reaching(group)?,
        pnu = in_sido("pnu", &all_sido)?,
        old_pnu = in_sido("old_pnu", &group.from_sido)?,
    );
    let reached = stage
        .connection()
        .prepare(&sql)?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()
        .context("DuckDB failed to read which link methods reach the group")?;
    Ok(methods
        .iter()
        .filter(|method| reached.contains(&method.name))
        .cloned()
        .collect())
}

/// The rows of the code change table that pair a 동 of the group: a `pair` row under one of its sido,
/// dated in the window or, for an official record, before it.
fn pairs_reaching(group: &LineageGroup) -> anyhow::Result<String> {
    let mut all_sido = group.from_sido.clone();
    all_sido.extend(group.to_sido.iter().cloned());
    Ok(format!(
        "kind = 'pair' AND level IN ('eupmyeondong', 'ri') AND old_code <> new_code \
         AND replace(effective_date, '-', '') <> '' AND replace(effective_date, '-', '') <= '{}' \
         AND (replace(effective_date, '-', '') >= '{}' OR source = 'official:parcel-history') \
         AND ({} OR {})",
        group.to_date.replace('-', ""),
        group.from_date.replace('-', ""),
        in_sido("old_code", &all_sido)?,
        in_sido("new_code", &all_sido)?
    ))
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

/// When the group was last derived under `rules`, to the whole second; `None` when it was not.
///
/// The oldest of the latest run markers of its later edition's sido (`parcel_lineage_run`, written
/// after the run's rows), when each names `rules`, the rules version of the methods that reach the
/// group ([`methods_reaching`]).
fn derived_at(
    stage: &DuckDbParquetStage,
    group: &LineageGroup,
    rules: &str,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    checked(group, rules)?;
    let sql = format!(
        "SELECT CASE WHEN count(*) = {} THEN min(marked_at) END FROM (\
           SELECT sido, arg_max(rules_version, derived_at_utc) AS rules, max(derived_at_utc) AS marked_at \
           FROM {LAKEHOUSE_CATALOG}.{LINEAGE_RUN_TABLE} \
           WHERE from_snapshot_id = '{}' AND to_snapshot_id = '{}' AND {} GROUP BY sido) \
         WHERE rules = '{rules}'",
        group.to_sido.iter().collect::<BTreeSet<_>>().len(),
        group.from_snapshot_id,
        group.to_snapshot_id,
        in_sido("sido", &group.to_sido)?
    );
    newest(stage, &sql, "derived_at_utc")
}

/// How the lineage of one group stands.
#[derive(Clone, Debug)]
pub struct Standing {
    /// The methods that reach the group, which it is derived with ([`methods_reaching`]).
    pub reaching: Vec<LinkMethod>,
    /// Why the group must be derived again; `None` when the lineage holds it.
    pub owed: Option<String>,
}

/// How the lineage of `group` stands under `methods` and the evidence of `sources`.
///
/// The derivation passes over a group by this answer and the parcel registry waits by it.
///
/// # Errors
/// Returns an error when a date is not `YYYY-MM-DD` or a table cannot be read.
pub fn standing(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    group: &LineageGroup,
    methods: &[LinkMethod],
) -> anyhow::Result<Standing> {
    // The methods the group's rows depend on: a change to another one leaves it as it is.
    let reaching = methods_reaching(stage, sources, group, methods)?;
    let rules = rules_version(&reaching);
    let changed = code_changes_since(stage, sources, group)?
        .max(number_changes_since(stage, sources, group)?)
        .max(relations_since(stage, sources, group)?);
    let owed = match (derived_at(stage, group, &rules)?, changed) {
        (None, _) => Some(format!("is not derived under {rules}")),
        (Some(derived), Some(changed)) if derived < changed => Some(format!(
            "was derived at {derived}, before its evidence changed at {changed}"
        )),
        _ => None,
    };
    Ok(Standing { reaching, owed })
}

/// Why the lineage must be derived again before the editions after `editions[from]` are registered
/// over it, one after the other; `None` when it holds every group of every pair.
///
/// An id is issued for good: over links of older rules, or of evidence that has changed since, a
/// renumbered parcel would take a new one.
///
/// # Errors
/// Returns an error when an edition holds no parcel, or as [`pair_groups`] and [`standing`].
pub fn owed(
    stage: &DuckDbParquetStage,
    sources: &LineageSources,
    editions: &[String],
    from: usize,
    methods: &[LinkMethod],
) -> anyhow::Result<Option<String>> {
    for (index, pair) in editions.windows(2).enumerate().skip(from) {
        let (before, after) = (
            Edition::of_snapshot(&pair[0])?,
            Edition::of_snapshot(&pair[1])?,
        );
        let groups = pair_groups(stage, sources, &before, &after, index == 0)?
            .with_context(|| format!("{} holds no parcel", after.snapshot_id))?;
        for group in groups {
            if let Some(why) = standing(stage, sources, &group, methods)?.owed {
                return Ok(Some(format!(
                    "the parcel lineage {} -> {} of 시도 {} {why}: run lineage_derive first",
                    before.name,
                    after.name,
                    group.to_sido.join(", ")
                )));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::{collections::BTreeMap, path::Path};

    use chrono::TimeZone as _;

    use crate::parcel_lineage_stage::{run_markers, MethodKind};

    fn set(prefixes: &[&str]) -> BTreeSet<String> {
        prefixes.iter().map(|&prefix| prefix.to_owned()).collect()
    }

    fn every_method() -> Vec<LinkMethod> {
        [
            ("code_change_official", MethodKind::Official),
            ("registration_conversion", MethodKind::Official),
            ("jibun_change", MethodKind::Official),
            ("parcel_number_change", MethodKind::Official),
            ("code_change_by_lots", MethodKind::Inferred),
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

    /// Three editions of sido 99, the sources of the links between them (all in by 2099-12-05), and
    /// the lineage's run markers, none written yet.
    fn synthetic(root: &Path) -> anyhow::Result<(DuckDbParquetStage, LineageSources)> {
        let stage = DuckDbParquetStage::open(root)?;
        stage.connection().execute_batch(
            "CREATE TABLE boundaries AS SELECT 'synthetic__parcel-' || edition AS source_snapshot_id, \
               '9999920100100010000' AS pnu FROM (VALUES ('209906'), ('209909'), ('209912')) AS held (edition); \
             CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
                                        effective_date VARCHAR, source VARCHAR, recorded_at_utc TIMESTAMPTZ); \
             INSERT INTO code_changes VALUES ('pair', '9999920100', '9999930100', 'eupmyeondong', \
               '2099-08-01', 'derived:code-go-kr:date+name:synthetic', '2099-12-05T00:00:00Z'); \
             CREATE TABLE relations (pnu VARCHAR, relation_kind VARCHAR, related_pnu VARCHAR, \
                                     parse_status VARCHAR, moved_at VARCHAR, ingested_at_utc TIMESTAMPTZ); \
             INSERT INTO relations VALUES \
               ('9999920100100020000', 'jibun_change_from', '9999920100100010000', 'parsed', '2099-07-15', \
                '2099-12-05T00:00:00Z'), \
               ('9999920100100040000', 'registration_conversion_from', '9999920100200030000', 'parsed', \
                '2099-10-02', '2099-12-05T00:00:00Z'); \
             CREATE TABLE number_changes (old_pnu VARCHAR, is_dong_level BOOLEAN, quarantine_reason VARCHAR, \
                                          changed_on DATE, ingested_at_utc TIMESTAMPTZ); \
             ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.silver; \
             CREATE TABLE lakehouse.silver.parcel_lineage_run (from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, \
               sido VARCHAR, rules_version VARCHAR, derivation_run_id VARCHAR, row_count BIGINT, \
               derived_at_utc TIMESTAMPTZ, marker_id VARCHAR);",
        )?;
        let sources = LineageSources {
            boundaries: "boundaries".to_owned(),
            code_changes: "code_changes".to_owned(),
            relations: "relations".to_owned(),
            number_changes: "number_changes".to_owned(),
        };
        Ok((stage, sources))
    }

    /// The marker of a derivation of `group` under `rules` on `day` of 2099-12, as the lane writes it
    /// after the run's rows.
    fn mark(
        stage: &DuckDbParquetStage,
        group: &LineageGroup,
        rules: &str,
        rows: u64,
        day: u32,
    ) -> anyhow::Result<()> {
        let derived_at = Utc
            .with_ymd_and_hms(2099, 12, day, 0, 0, 0)
            .single()
            .context("one instant")?;
        let (_, query) = run_markers(
            group,
            "parcel-lineage-synthetic",
            rules,
            derived_at,
            &BTreeMap::from([("99".to_owned(), rows)]),
        )?;
        stage.connection().execute_batch(&format!(
            "INSERT INTO lakehouse.silver.parcel_lineage_run {query}"
        ))?;
        Ok(())
    }

    /// [`synthetic`] with both windows derived under every method on 2099-12-10.
    fn derived(root: &Path) -> anyhow::Result<(DuckDbParquetStage, LineageSources)> {
        let (stage, sources) = synthetic(root)?;
        for group in [
            window("209906", "209909", true),
            window("209909", "209912", false),
        ] {
            let reaching = methods_reaching(&stage, &sources, &group, &every_method())?;
            mark(&stage, &group, &rules_version(&reaching), 1, 10)?;
        }
        Ok((stage, sources))
    }

    /// Why the registry would wait before the editions after the one at `from`.
    fn waits(
        stage: &DuckDbParquetStage,
        sources: &LineageSources,
        from: usize,
        methods: &[LinkMethod],
    ) -> anyhow::Result<Option<String>> {
        let editions =
            ["209906", "209909", "209912"].map(|name| format!("synthetic__parcel-{name}"));
        owed(stage, sources, &editions, from, methods)
    }

    #[test]
    fn the_registry_starts_over_a_lineage_of_the_rules_and_evidence_in_force() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let (stage, sources) = derived(root.path())?;
        assert_eq!(waits(&stage, &sources, 0, &every_method())?, None);
        Ok(())
    }

    #[test]
    fn the_registry_waits_over_a_lineage_of_older_rules() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let (stage, sources) = derived(root.path())?;
        let mut newer = every_method();
        newer[4].version = 2;
        // The later pair is derived again already, the earlier one is not.
        let later = window("209909", "209912", false);
        let reaching = methods_reaching(&stage, &sources, &later, &newer)?;
        mark(&stage, &later, &rules_version(&reaching), 1, 11)?;
        assert_eq!(
            waits(&stage, &sources, 0, &newer)?.as_deref(),
            Some(
                "the parcel lineage 209906 -> 209909 of 시도 99 is not derived under \
                 parcel-lineage.v3+jibun_change.1,code_change_by_lots.2: run lineage_derive first"
            )
        );
        // An edition registered already is not registered again, so its lineage is not asked about.
        assert_eq!(waits(&stage, &sources, 1, &newer)?, None);
        Ok(())
    }

    #[test]
    fn the_registry_waits_over_a_lineage_older_than_its_evidence() -> anyhow::Result<()> {
        for late in [
            "INSERT INTO relations VALUES ('9999920100100060000', 'jibun_change_from', \
               '9999920100100050000', 'parsed', '2099-07-20', '2099-12-15T00:00:00Z')",
            "INSERT INTO code_changes VALUES ('pair', '9999920300', '9999930300', 'eupmyeondong', \
               '2099-08-20', 'derived:code-go-kr:date+name:synthetic', '2099-12-15T00:00:00Z')",
        ] {
            let root = tempfile::tempdir()?;
            let (stage, sources) = derived(root.path())?;
            stage.connection().execute_batch(late)?;
            assert_eq!(
                waits(&stage, &sources, 0, &every_method())?.as_deref(),
                Some(
                    "the parcel lineage 209906 -> 209909 of 시도 99 was derived at 2099-12-10 00:00:00 UTC, \
                     before its evidence changed at 2099-12-15 00:00:00 UTC: run lineage_derive first"
                ),
                "{late}"
            );
        }
        Ok(())
    }

    #[test]
    fn dropping_a_method_derives_again_only_the_groups_it_reaches() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        // The earliest pair holds a number change, the next also a conversion; the lots of a 동 reach both.
        let (stage, sources) = derived(root.path())?;
        let groups = [
            window("209906", "209909", true),
            window("209909", "209912", false),
        ];
        let rules = |group: &LineageGroup, methods: &[LinkMethod]| -> anyhow::Result<String> {
            Ok(rules_version(
                &standing(&stage, &sources, group, methods)?.reaching,
            ))
        };
        assert_eq!(
            [
                rules(&groups[0], &every_method())?,
                rules(&groups[1], &every_method())?
            ],
            [
                "parcel-lineage.v3+jibun_change.1,code_change_by_lots.1",
                "parcel-lineage.v3+registration_conversion.1,jibun_change.1,code_change_by_lots.1"
            ]
        );
        let derived_again = |methods: &[LinkMethod]| -> anyhow::Result<Vec<bool>> {
            groups
                .iter()
                .map(|group| Ok(standing(&stage, &sources, group, methods)?.owed.is_some()))
                .collect()
        };
        let without = |name: &str| -> Vec<LinkMethod> {
            every_method()
                .into_iter()
                .filter(|method| method.name != name)
                .collect()
        };
        assert_eq!(derived_again(&every_method())?, [false, false]);
        assert_eq!(derived_again(&without("jibun_change"))?, [true, true]);
        assert_eq!(
            derived_again(&without("code_change_by_lots"))?,
            [true, true]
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
        // Every method of the later group off: it is marked with no row, and then held.
        let off = [&every_method()[..1], &every_method()[3..4]].concat();
        assert_eq!(rules(&groups[1], &off)?, "parcel-lineage.v3");
        mark(&stage, &groups[1], &rules(&groups[1], &off)?, 0, 11)?;
        assert_eq!(derived_again(&off)?, [true, false]);
        assert_eq!(derived_again(&every_method())?, [false, true]);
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
