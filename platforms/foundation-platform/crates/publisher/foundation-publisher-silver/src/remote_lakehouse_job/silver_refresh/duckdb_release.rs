//! A release appended to `main` as its changes without Spark and without a branch.
//!
//! The lane's export left the release as gzip JSON Lines handoffs on R2. `DuckDB` inside the
//! publisher copies them once into a local Parquet file in the lane's state directory, checks the
//! rows, compares the copy with the current rows of `main` at one pinned snapshot bucket by
//! bucket (`release_compare_stage`), and the publisher appends every bucket's changed rows in one
//! commit that records the release's objects, its change record and its edition. A reader never
//! sees half a release, and a release whose check fails is never committed: write-audit-publish
//! with the audit before the one write.
//!
//! It replaces `silver_scalar_handoff_to_lakehouse.py` (the load onto a load branch) and
//! `silver_release_compare.py` (the compare onto a changes branch) for a lane whose contract says
//! `engine: duckdb`. A job that composes its release from other tables rather than from Bronze
//! objects appends it the same way ([`CompareTarget`] beside a lane's).

use foundation_shared_kernel::settings;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, LakehouseDataCommitter, Reason, RowAccount, Said, StagedFile, Unit,
};
use foundation_publisher_core::{
    acceptance_gates, code_change, received_through::received_through,
};
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseTableContract,
};
use lakehouse_infrastructure::IcebergRestCatalog;
use sha2::{Digest, Sha256};

use super::{land, lane::LaneContract};
use crate::{
    duckdb_parquet_stage::{
        epoch, literal, sql_path, with_contract_columns, work_store_secret, DuckDbParquetStage,
        LakehouseRead, STAGED_FILE_BYTES,
    },
    release_compare_stage::{
        buckets, check_pnu_null_share, check_release, compare_bucket, copy_release, edition_text,
        fold, past, release_relation, tolerate, BucketChanges, CompareRule, GeometryTolerance,
        HistoryChange, Stamp, HISTORY_GATE,
    },
    row_account_count::{add_held, release_account, rows_by_group, Replaces},
    silver_changes,
};

/// The summary keys a release compare's commit carries (`changelog.py`, `lakehouse_ingest.py`).
const CHANGE_RECORD_KEY: &str = "foundation.change-record";
const CHANGE_RECORD_RELEASE_COMPARE: &str = "silver-release-compare";
const CHANGED_KEY_ROWS_KEY: &str = "foundation.change-record.changed-key-rows";
const REMOVED_KEYS_KEY: &str = "foundation.change-record.removed-keys";
const EDITION_KEY: &str = "foundation.edition";
const RELEASE_VERSION_KEY: &str = "foundation.compare-release-version";
/// The file beside the copy that says the copy is whole, and of which release.
const COPY_MARKER: &str = "release.json";
const COPY_FILE: &str = "release.parquet";
/// The copy with its equal rows folded, when it has any.
const FOLDED_FILE: &str = "release-folded.parquet";

/// What a release's append did, for the lane's log and evidence.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ReleaseAppend {
    /// The table appended to.
    pub table: String,
    /// The release's `source_snapshot_id`.
    pub source_snapshot_id: String,
    /// `duckdb`.
    pub engine: &'static str,
    /// `appended`, or `already_appended` when `main` recorded the release's objects already.
    pub outcome: &'static str,
    /// The release's rows.
    pub release_rows: u64,
    /// Of them, the rows equal in every column to another one, folded into it.
    pub folded_rows: u64,
    /// The changed keys that lose rows by this append.
    pub fewer_row_keys: u64,
    /// The compare buckets.
    pub buckets: usize,
    /// The rows of the keys that changed.
    pub changed_key_rows: u64,
    /// The removal markers.
    pub removed_keys: u64,
    /// Changed keys the lane's geometry tolerance kept unchanged.
    pub tolerated_keys: u64,
    /// The rows and removal markers an edition set under the ones held says for the one after it (`past::close`).
    pub seam_rows: u64,
    /// What the release does to the records the table's units hold, for a table [`HISTORY_GATE`] names.
    pub history: Option<HistoryChange>,
    /// The files the commit added.
    pub staged_files: usize,
    /// Their bytes.
    pub staged_bytes: u64,
    /// Seconds the release copy took.
    pub copy_seconds: f64,
    /// Seconds the compare took.
    pub compare_seconds: f64,
    /// Seconds the commit took.
    pub commit_seconds: f64,
    /// The commit's snapshot, when it appended.
    pub snapshot_id: Option<i64>,
}

/// The release handed over: its identity, the objects it is, and where its rows are.
pub struct Release<'a> {
    /// The rows' `source_snapshot_id`.
    pub identity: &'a str,
    /// What `main` records as loaded: a lane's Bronze objects, or the identity of what a job
    /// composed (one per release, so a retry finds it appended).
    pub objects: &'a [String],
    /// The received files the release was read from; none of one a job composed of tables.
    pub received: &'a [String],
    /// The rows: gzip JSON Lines handoffs the stage's keys read (`s3://bucket/key`), or local
    /// Parquet parts.
    pub handoffs: &'a [String],
    /// The rows the exports said they wrote, when every export of this run said so.
    pub expected_rows: Option<u64>,
    /// The work store the handoffs are in (W140), when they are there rather than in the lane's
    /// bucket: the stage reads them with the task role's credentials, inside AWS.
    pub work_store: Option<&'a foundation_outbox::object_storage::WorkStoreSettings>,
    /// What the exports' summaries say of the rows they read (`row_account_count::said_of_summary`): the
    /// release's row account counts the ones they did not write as read and dropped, and the cells they read.
    pub said: &'a Said,
    /// The code version the release is loaded again under (`code_change::rebuild`), named in its commit's summary.
    pub rebuild: Option<&'a str>,
    /// The rows are changes: they speak for the keys they name alone, a row marked in the table's removal column
    /// ends its key, and a release of no row (days on which nothing changed) is recorded.
    pub changes: bool,
    /// What a removed row of changes that leaves its key out names the row it ends by (`spoken_for`).
    pub named_by: &'a [&'a str],
    /// The whole release the changes are laid on before anything is compared ([`laid`]): the two are then one whole
    /// release under the changes' identity. Without it the changes are compared with `main` alone.
    pub laid_on: Option<&'a Release<'a>>,
    /// The release is older than ones the table holds and was named to be set between them
    /// (`release_compare_stage::past`): no current row changes. Any other older release is refused.
    pub past: bool,
}

/// What a compare append needs of the table it appends to: a lane's contract says it
/// ([`Self::of_lane`]), and a job that composes its release says it the same way.
pub struct CompareTarget<'a> {
    /// The table.
    pub table: lakehouse_domain::TableName,
    /// The content columns the compare reads beside the key.
    pub content: &'a [String],
    /// The key prefix a compare bucket is cut by.
    pub bucket_prefix_length: u32,
    /// The buckets are listed from the release alone.
    pub release_buckets_only: bool,
    /// The column a release holds one value of and speaks for alone (a price's year): only the
    /// rows of `main` under that value are compared, and its editions follow one another there.
    pub release_scope: Option<&'a str>,
    /// The geometry tolerance a changed key is judged by, if the lane declares one.
    pub geometry_tolerance: Option<&'a str>,
    /// Where the release copy, the spill and the staged files live: the SSD, not a slow disk.
    pub root: PathBuf,
}

impl<'a> CompareTarget<'a> {
    /// A lane's target, under [`DUCKDB_ROOT_ENV`].
    ///
    /// # Errors
    /// The environment names no root.
    pub(in crate::remote_lakehouse_job) fn of_lane(
        contract: &'a LaneContract,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            table: contract.table,
            content: &contract.compare_content,
            bucket_prefix_length: contract.compare_bucket_prefix_length,
            release_buckets_only: contract.compare_release_buckets_only,
            release_scope: contract.compare_release_scope.as_deref(),
            geometry_tolerance: contract.compare_geometry_tolerance.as_deref(),
            root: duckdb_root(contract)?,
        })
    }
}

fn seconds(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 10.0).round() / 10.0
}

/// Where a lane loaded by `DuckDB` keeps its release copy, its spill and its staged files: the SSD
/// (the AWS lane sets it to its task's work disk), not the lane's state directory.
const DUCKDB_ROOT_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_DUCKDB_ROOT";

/// This lane's directory under [`DUCKDB_ROOT_ENV`].
fn duckdb_root(contract: &LaneContract) -> anyhow::Result<PathBuf> {
    let root = settings::one(DUCKDB_ROOT_ENV)?
        .with_context(|| format!("{DUCKDB_ROOT_ENV} names where a DuckDB lane works"))?;
    Ok(PathBuf::from(root).join(contract.lane.id()))
}

/// Removes the stage directories an earlier run left when it was killed (a stage removes its own
/// when it ends): gigabytes of spill nothing reads again.
fn remove_dead_stages(parent: &Path) -> anyhow::Result<()> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Ok(());
    };
    for entry in entries {
        let path = entry?.path();
        let dead = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".duckdb-stage-"));
        if dead && path.is_dir() {
            std::fs::remove_dir_all(&path)
                .with_context(|| format!("cannot remove {}", path.display()))?;
        }
    }
    Ok(())
}

/// The copy of `release` in `directory`, made now unless a whole copy of this release is
/// there. Returns the copy's path and its row count.
fn release_copy(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    release: &Release<'_>,
    directory: &Path,
) -> anyhow::Result<(PathBuf, u64)> {
    let (copy, marker) = (directory.join(COPY_FILE), directory.join(COPY_MARKER));
    if let Ok(raw) = std::fs::read(&marker) {
        let held: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
        if held["identity"] == release.identity && copy.is_file() {
            if let Some(rows) = held["rows"].as_u64() {
                println!(
                    "silver-refresh {}: the release copy of {} is whole ({rows} rows); not copied again",
                    contract.table_name, release.identity
                );
                return Ok((copy, rows));
            }
        }
    }
    // No marker, or another release's: nothing here is a copy of this release.
    if directory.exists() {
        std::fs::remove_dir_all(directory)
            .with_context(|| format!("cannot empty {}", directory.display()))?;
    }
    std::fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    let rows = copy_release(stage, contract, release.handoffs, &copy)?;
    let partial = marker.with_extension("partial");
    std::fs::write(
        &partial,
        serde_json::json!({"identity": release.identity, "rows": rows}).to_string(),
    )?;
    std::fs::rename(&partial, &marker)
        .with_context(|| format!("cannot finish {}", marker.display()))?;
    Ok((copy, rows))
}

/// `main` as it stands at snapshot `head`, copied once into `directory` and read from there
/// (the compare reads `main` once per pass). Returns the copy as a relation.
///
/// For a table whose files hold every compare bucket's keys (it is partitioned by a hash of the
/// key), a bucket's read of `main` prunes nothing: every pass of every bucket read all of it from
/// R2 again. 2026-11-21, `silver.building_register_unit_areas` (32 files, 8 GiB, 28 buckets): 24
/// minutes for the first bucket while R2 range requests from the host stalled for up to 171
/// seconds each; the run could not end inside its limit. A snapshot never changes, so a whole copy
/// of the same snapshot is read again by a retry; a copy of another snapshot is removed.
fn main_copy(
    stage: &DuckDbParquetStage,
    main: &str,
    head: i64,
    directory: &Path,
) -> anyhow::Result<String> {
    let copy = directory.join(format!("main-{head}.parquet"));
    for entry in std::fs::read_dir(directory)
        .with_context(|| format!("cannot list {}", directory.display()))?
    {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("main-") && path != copy {
            std::fs::remove_file(&path)
                .with_context(|| format!("cannot remove {}", path.display()))?;
        }
    }
    if !copy.is_file() {
        let partial = copy.with_extension("partial");
        stage
            .connection()
            .execute_batch(&format!(
                "COPY (SELECT * FROM {main}) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
                sql_path(&partial)?
            ))
            .with_context(|| format!("DuckDB failed to copy main at snapshot {head}"))?;
        std::fs::rename(&partial, &copy)
            .with_context(|| format!("cannot finish {}", copy.display()))?;
    }
    release_relation(&copy)
}

/// The one value the copy holds of `column`: its edition, or what it speaks for.
fn one_value(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    release: &str,
    column: &str,
) -> anyhow::Result<String> {
    let mut statement = stage.connection().prepare(&format!(
        "SELECT DISTINCT {} FROM {release} LIMIT 2",
        edition_text(contract, column)?
    ))?;
    let found = statement
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    match found.as_slice() {
        [Some(edition)] if !edition.is_empty() => Ok(edition.clone()),
        other => bail!("a staged release is one {column}, not {other:?}"),
    }
}

/// Refuses a `main` that holds a row loaded at or after this run's instant.
fn refuse_later_rows(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    main: &str,
    run_at: DateTime<Utc>,
) -> anyhow::Result<()> {
    let table = contract.table_name;
    let later: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM (SELECT 1 FROM {main} WHERE ingested_at_utc >= {} LIMIT 1)",
            epoch(run_at)
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        later == 0,
        "{table} holds a row loaded at or after this run's instant {run_at}; its rows would not outrank it"
    );
    Ok(())
}

/// The editions of `main`'s rows and of `recorded` that are newer than `edition`.
fn newer_editions(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    main: &str,
    (column, edition): (&str, &str),
    recorded: &BTreeSet<String>,
) -> anyhow::Result<Vec<String>> {
    let newest: Option<String> = stage.connection().query_row(
        &format!(
            "SELECT max({}) FROM {main}",
            edition_text(contract, column)?
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(recorded
        .iter()
        .cloned()
        .chain(newest)
        .filter(|held| held.as_str() > edition)
        .collect())
}

/// Both sides of a release of changes: the rows it leaves standing, and of `main` the keys it names, read once. A key
/// it marks removed is then one `main` holds and the release does not, as in the compare of a whole release.
///
/// A row marked removed that leaves its key out names the rows it ends by `named_by` instead: those `main` holds under
/// other keys than the release's own.
fn spoken_for(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    named_by: &[&str],
    copied: &str,
    main: &str,
) -> anyhow::Result<(String, String)> {
    let removal = crate::silver_changes::removal_column(contract)
        .with_context(|| format!("{} marks no key removed", contract.table_name))?;
    let same = |columns: &[&str]| {
        columns
            .iter()
            .map(|column| format!("m.{column} IS NOT DISTINCT FROM c.{column}"))
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    let by_key = same(&rule.key);
    let mut speaks = format!("SELECT m.* FROM {main} m SEMI JOIN {copied} c ON {by_key}");
    let keyless = format!(
        "{removal} IS NOT NULL AND {} = '{}'",
        rule.key[0],
        crate::land_use_silver_export::KEY_NOT_GIVEN
    );
    if !named_by.is_empty() {
        speaks.push_str(&format!(
            " UNION ALL SELECT m.* FROM {main} m SEMI JOIN (SELECT * FROM {copied} WHERE {keyless}) c ON {} \
             WHERE NOT EXISTS (SELECT 1 FROM {copied} c WHERE {by_key})",
            same(named_by)
        ));
    }
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE spoken_for AS {speaks}"
    ))?;
    // A provider that changes a key it never gave is seen here: its row is new all the same, and counted.
    let unheld: String = stage.connection().query_row(
        &format!(
            "SELECT coalesce(string_agg(how || '=' || keys, ' ' ORDER BY how), '-') FROM (\
             SELECT regexp_extract(source_record_id, '#([^#]*)$', 1) AS how, count(*) AS keys \
             FROM {copied} c ANTI JOIN spoken_for m ON {by_key} WHERE NOT ({keyless}) GROUP BY how)"
        ),
        [],
        |row| row.get(0),
    )?;
    println!(
        "silver-refresh {}: keys main did not hold, by the change that first names them: {unheld}",
        contract.table_name
    );
    Ok((
        format!("(SELECT * FROM {copied} WHERE {removal} IS NULL)"),
        "spoken_for".to_owned(),
    ))
}

/// Leaves as the temp table `ended_rows` the rows of `stated` ([`silver_changes::ENDED`]) the table keeps, marked removed
/// at the run's instant: those of keys neither `standing`, the release's own rows, nor any version of `history` holds.
/// Returns how many.
fn ended_rows(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    stated: &str,
    (standing, history): (&str, &str),
    run_at: DateTime<Utc>,
) -> anyhow::Result<u64> {
    let count = |relation: &str| -> anyhow::Result<u64> {
        let rows: i64 = stage.connection().query_row(
            &format!("SELECT count(*) FROM {relation}"),
            [],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(rows)?)
    };
    // A table's every version is read only for a release that says any.
    if count(stated)? == 0 {
        return Ok(0);
    }
    let same = rule
        .key
        .iter()
        .map(|key| format!("h.{key} IS NOT DISTINCT FROM s.{key}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let instant = format!("{} AS ingested_at_utc", epoch(run_at));
    let columns = contract
        .columns
        .iter()
        .map(|column| match column.name {
            "ingested_at_utc" => instant.clone(),
            name if Some(name) == silver_changes::removal_column(contract) => {
                format!("'{}' AS {name}", silver_changes::REMOVED)
            }
            name => name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE ended_rows AS SELECT {columns} FROM {stated} s \
         WHERE NOT EXISTS (SELECT 1 FROM {standing} h WHERE {same}) \
           AND NOT EXISTS (SELECT 1 FROM {history} h WHERE {same})"
    ))?;
    count("ended_rows")
}

/// `copied`, changes, laid on the whole release `base`: every row of `base` but those the changes speak for, and the
/// rows the changes leave standing, all of the release `identity`. The rows of `base` they end stay in `spoken_for`.
fn laid(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    named_by: &[&str],
    (copied, identity): (&str, &str),
    base: &str,
) -> anyhow::Result<String> {
    let (standing, ended) = spoken_for(stage, contract, rule, named_by, copied, base)?;
    let same = rule
        .key
        .iter()
        .map(|key| format!("b.{key} IS NOT DISTINCT FROM e.{key}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(format!(
        "(SELECT * REPLACE ({} AS source_snapshot_id) FROM (SELECT b.* FROM {base} b ANTI JOIN {ended} e ON {same} \
         UNION ALL SELECT * FROM {standing}))",
        literal(identity)
    ))
}

/// The rows of `relation` a release that holds `value` of `column` alone speaks for.
fn within(relation: &str, column: &str, value: &str) -> String {
    format!(
        "(SELECT * FROM {relation} WHERE {column} = {})",
        literal(value)
    )
}

/// A staged file's name: the table, the release and the bucket, so a retry of the same release
/// names the same objects and never a run's instant.
fn staged_name(table: &str, identity: &str, bucket: usize) -> String {
    let short = table.rsplit('.').next().unwrap_or(table).replace('_', "-");
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    format!("{short}-{}-b{bucket:04}", &digest[..16])
}

/// `N`, when the table is partitioned by `bucket(N, key)` alone, its key one column: a release's
/// changes are then written one file set per bucket (`write_bucketed`).
fn key_buckets(contract: &LakehouseTableContract, rule: &CompareRule) -> Option<u32> {
    let [part] = contract.partition_spec else {
        return None;
    };
    let [key] = rule.key.as_slice() else {
        return None;
    };
    let (buckets, column) = part
        .strip_prefix("bucket(")?
        .strip_suffix(')')?
        .split_once(',')?;
    (column.trim() == *key)
        .then(|| buckets.trim().parse().ok())
        .flatten()
}

/// The table's contract and its compare rule over `content`, when this path can append to it.
///
/// # Errors
/// The compare is one this path does not do: a partition other than the edition or one hash
/// bucket of the key.
pub(in crate::remote_lakehouse_job) fn fits(
    table: &str,
    content: &[String],
) -> anyhow::Result<(&'static LakehouseTableContract, CompareRule)> {
    let table_contract = industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no contract for {table}"))?;
    let rule = CompareRule::of(table_contract, content)?;
    // A release is one edition, so a table partitioned by its edition column gets one partition
    // per release; the committer refuses a file that is not (`manifest_entry`).
    ensure!(
        table_contract
            .partition_spec
            .iter()
            .all(|part| Some(*part) == rule.edition_column)
            || key_buckets(table_contract, &rule).is_some(),
        "{table} is partitioned by {:?}: a staged file must be one partition, and this path splits by none but the edition",
        table_contract.partition_spec
    );
    Ok((table_contract, rule))
}

/// Appends `release` to the target's table as its changes, in one commit; returns what it did.
///
/// # Errors
/// The table cannot be compared this way (a partition the path does not split by), a check of the
/// release fails, `main` moved under the compare (`HeadMoved`: the next run compares again from the
/// kept copy), or `DuckDB` or the catalog fails.
pub async fn append_release(
    target: &CompareTarget<'_>,
    catalog: &IcebergRestCatalog,
    release: &Release<'_>,
) -> anyhow::Result<ReleaseAppend> {
    let table = target.table;
    let (table_contract, rule) = fits(table.as_str(), target.content)?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // A table is born on its first commit.
    committer.create_table_if_absent(table_contract).await?;
    let ingested = catalog
        .load_ingested_batch_objects(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    let held: Vec<&String> = release
        .objects
        .iter()
        .filter(|object| ingested.contains(*object))
        .collect();
    let mut report = ReleaseAppend {
        table: table.to_string(),
        source_snapshot_id: release.identity.to_owned(),
        engine: "duckdb",
        outcome: "already_appended",
        release_rows: 0,
        folded_rows: 0,
        fewer_row_keys: 0,
        buckets: 0,
        changed_key_rows: 0,
        removed_keys: 0,
        tolerated_keys: 0,
        seam_rows: 0,
        history: None,
        staged_files: 0,
        staged_bytes: 0,
        copy_seconds: 0.0,
        compare_seconds: 0.0,
        commit_seconds: 0.0,
        snapshot_id: None,
    };
    if held.len() == release.objects.len() {
        return Ok(report);
    }
    ensure!(
        held.is_empty(),
        "main records {} of the release's {} objects; a release is one commit",
        held.len(),
        release.objects.len()
    );
    // Read before the long compare: an edition set under those held says nothing of it.
    let read = if release.past {
        None
    } else {
        received_through(release.received.iter().map(String::as_str)).await?
    };
    if table_contract.current_table().is_some() {
        // Built here when it never was and its history is small: the compare
        // then reads it from its first run on, and never the history.
        committer.follow_current_of(table_contract).await?;
    }
    let head = catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .first()
        .map(|snapshot| snapshot.snapshot_id);
    let recorded = catalog
        .load_recorded_editions(table)
        .await?
        .unwrap_or_default();
    let shape = committer.table_shape(table).await?;
    // Read before the stage opens: a DuckDB connection is not held across an await.
    let head_rows = match head {
        Some(head) => {
            Some(crate::silver_load_pass::rows_at_head(catalog, table_contract, head).await?)
        }
        None => None,
    };
    let root = &target.root;
    let (stages, copies) = (root.join("stage"), root.join("release-copy"));
    remove_dead_stages(&stages)?;
    // The staged files live as long as the stage: it is kept until the append is done.
    // Asked before the stage opens (a DuckDB connection is not Send across an await), just before
    // the copy, the only step that reads the handoffs.
    let work_store = match release.work_store {
        Some(store) => Some(work_store_secret(store)?),
        None => None,
    };
    let stage = DuckDbParquetStage::open_reading_lakehouse(&stages, &LakehouseRead::from_env()?)?;
    if let Some(secret) = work_store {
        stage
            .connection()
            .execute_batch(&secret)
            .map_err(|_| anyhow::anyhow!("DuckDB refused the work store's credentials"))?;
    }
    let head_rows = head_rows.map(|rows| rows.open(&stage)).transpose()?;
    let started = Instant::now();
    let (copy, rows) = release_copy(&stage, table_contract, release, &copies)?;
    report.copy_seconds = seconds(started);
    let copied = release_relation(&copy)?;
    report.release_rows = if release.changes && rows == 0 {
        0
    } else {
        check_release(
            &stage,
            table_contract,
            &copied,
            release.identity,
            release.expected_rows,
        )?
    };
    ensure!(
        rows == report.release_rows,
        "the release copy of {table} changed after it was made"
    );

    let (copied, stated) = match silver_changes::removal_column(table_contract) {
        Some(state) if release.changes => (
            format!(
                "(SELECT * FROM {copied} WHERE {state} IS DISTINCT FROM '{}')",
                silver_changes::ENDED
            ),
            Some(within(&copied, state, silver_changes::ENDED)),
        ),
        _ => (copied, None),
    };
    let copied = match release.laid_on {
        Some(base) => {
            let (copy, _) = release_copy(&stage, table_contract, base, &copies.join("base"))?;
            let whole = release_relation(&copy)?;
            report.release_rows += check_release(
                &stage,
                table_contract,
                &whole,
                base.identity,
                base.expected_rows,
            )?;
            laid(
                &stage,
                table_contract,
                &rule,
                release.named_by,
                (&copied, release.identity),
                &whole,
            )?
        }
        None => copied,
    };
    let changes = release.changes && release.laid_on.is_none();

    let every_version = |head| {
        crate::duckdb_parquet_stage::table_at(
            table.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(head),
        )
    };
    let main = match (&head_rows, head) {
        // What an edition set under the ones held is compared with is not current any more.
        (Some(_), Some(head)) if release.past => {
            with_contract_columns(stage.connection(), table_contract, &every_version(head)?)?
        }
        (Some(rows), _) => {
            with_contract_columns(stage.connection(), table_contract, rows.relation())?
        }
        // A table with no snapshot holds no row: every key of the release is new.
        (None, _) => format!("(SELECT * FROM {copied} WHERE false)"),
    };
    let main = match head {
        Some(head) if key_buckets(table_contract, &rule).is_some() => {
            let started = Instant::now();
            let directory = if release.past {
                copies.join("versions")
            } else {
                copies.clone()
            };
            std::fs::create_dir_all(&directory)
                .with_context(|| format!("cannot create {}", directory.display()))?;
            let local = main_copy(&stage, &main, head, &directory)?;
            println!(
                "silver-refresh {table}: main at snapshot {head} copied once in {:.1} s; every bucket compares with the copy",
                seconds(started)
            );
            local
        }
        _ => main,
    };
    let (copied, main) = if changes {
        spoken_for(
            &stage,
            table_contract,
            &rule,
            release.named_by,
            &copied,
            &main,
        )?
    } else {
        (copied, main)
    };
    // One instant for the run, on every appended row.
    let run_at = DateTime::from_timestamp(Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let edition = rule
        .edition_column
        .map(|column| {
            // Changes may leave no row standing to read it from.
            if changes && column == "source_snapshot_id" {
                return Ok(release.identity.to_owned());
            }
            one_value(&stage, table_contract, &copied, column)
        })
        .transpose()?;
    // Over every row `main` holds, not only its current ones: a removal marker loaded later than
    // this run would outrank the release's rows of its key.
    let history = match head {
        Some(head) if !release.past => every_version(head)?,
        _ => main.clone(),
    };
    refuse_later_rows(&stage, table_contract, &history, run_at)?;
    let ended = stated
        .map(|stated| {
            let held = (copied.as_str(), history.as_str());
            ended_rows(&stage, table_contract, &rule, &stated, held, run_at)
        })
        .transpose()?
        .unwrap_or(0);
    // Of what the release speaks for, `main` may hold a newer edition: an earlier one that arrives
    // after it changes nothing, and is recorded so it is not read again. A table whose releases
    // speak for all of it is given them in order.
    // shortcut: a newer edition that changed no row at all is not seen here, for its rows name the
    // edition before it; when one appears, record each commit's scope beside its edition.
    let scope = target
        .release_scope
        .map(|column| {
            Ok::<_, anyhow::Error>((column, one_value(&stage, table_contract, &copied, column)?))
        })
        .transpose()?;
    let stamp = Stamp {
        source_snapshot_id: release.identity,
        edition: edition.as_deref(),
        run_at,
    };
    ensure!(
        !release.past || edition.is_some(),
        "{table} orders its releases by no edition: none is set under the ones held"
    );
    let mut after = None;
    let (main, outranked) = match (&scope, rule.edition_column.zip(edition.as_deref())) {
        (scope, Some((_, own))) if release.past => {
            ensure!(
                scope.is_none() && !release.changes && release.laid_on.is_none(),
                "{table}: only a whole release of a table each release speaks for all of is set under the ones held"
            );
            // The changes laid on the vintage before it may be of days after it.
            let over = recorded
                .iter()
                .find(|held| held.as_str() < own && land::is_changes(held));
            ensure!(over.is_none(), "{table}: {own} is not set over the daily changes {over:?} the table holds before it");
            after = past::next(&stage, table_contract, &rule, &history, own, &recorded)?;
            ensure!(
                after.is_some(),
                "{table} holds no edition after {own}: it is loaded as every new one is"
            );
            (
                past::before(table_contract, &rule, &history, stamp)?,
                Vec::new(),
            )
        }
        (Some((column, value)), Some(own)) => (
            within(&main, column, value),
            newer_editions(
                &stage,
                table_contract,
                &within(&history, column, value),
                own,
                &BTreeSet::new(),
            )?,
        ),
        (Some((column, _)), None) => {
            bail!("{table} orders the releases of one {column} by no edition")
        }
        (None, own) => {
            if let Some(own) = own {
                let newer = newer_editions(&stage, table_contract, &history, own, &recorded)?;
                ensure!(
                    newer.is_empty(),
                    "edition {} is older than the held editions {newer:?}; versions are appended in edition order",
                    own.1
                );
            }
            (main, Vec::new())
        }
    };
    // Before anything of the release is staged (the Spark load judged it before its first batch).
    if let Some(outcome) =
        check_pnu_null_share(&stage, table_contract, &copied, head.map(|_| main.as_str()))?
    {
        println!("silver-refresh {table}: silver-release-pnu-null-share {outcome}");
    }
    let started = Instant::now();
    let sides: Vec<&str> = if target.release_buckets_only {
        vec![copied.as_str()]
    } else {
        vec![copied.as_str(), main.as_str()]
    };
    let length = target.bucket_prefix_length;
    let every = if outranked.is_empty() {
        buckets(&stage, &rule, &sides, length)?
    } else {
        println!("silver-refresh {table}: {scope:?} is held in the newer edition {outranked:?}; no row of {} is appended", release.identity);
        Vec::new()
    };
    report.buckets = every.len();
    let (copied, folded) = fold(
        &stage,
        table_contract,
        copied,
        &every,
        (rule.key[0], length),
        &copies.join(FOLDED_FILE),
    )?;
    report.folded_rows = folded.values().sum();
    println!(
        "silver-refresh {table}: {} rows of the release equal another in every column and are folded into it",
        report.folded_rows
    );
    let mut files: Vec<StagedFile> = Vec::new();
    let tolerance = target
        .geometry_tolerance
        .map(|raw| GeometryTolerance::parse(raw, table_contract, &rule))
        .transpose()?;
    let hash_buckets = key_buckets(table_contract, &rule);
    let mut gathered = false;
    let mut history_change =
        acceptance_gates::judges(HISTORY_GATE, table.as_str())?.then(HistoryChange::default);
    for (index, bucket) in every.iter().enumerate() {
        let in_bucket = bucket.predicate(rule.key[0], length);
        let found = compare_bucket(
            &stage,
            table_contract,
            &rule,
            &format!("(SELECT * FROM {copied} WHERE {in_bucket})"),
            &main,
            &in_bucket,
            stamp,
        )?;
        if let Some(change) = &mut history_change {
            change.add_bucket(&stage, &rule)?;
        }
        let tolerated = match &tolerance {
            Some(tolerance) => tolerate(
                &stage,
                table_contract,
                &rule,
                &format!("(SELECT * FROM {copied} WHERE {in_bucket})"),
                &main,
                &in_bucket,
                tolerance,
            )?,
            None => 0,
        };
        report.tolerated_keys += tolerated;
        let found = BucketChanges {
            changed_keys: found.changed_keys - tolerated,
            ..found
        };
        println!(
            "silver-refresh {table} bucket {}: {} changed keys ({tolerated} more within the geometry tolerance) and {} removal markers",
            bucket.label(),
            found.changed_keys,
            found.removed_keys
        );
        report.removed_keys += found.removed_keys;
        report.fewer_row_keys += found.fewer_row_keys;
        if found.changed_keys + found.removed_keys == 0 {
            continue;
        }
        let mut appended = vec![("rc_changes", index)];
        if let Some(after) = &after {
            let (rows, markers) = past::close(
                &stage,
                table_contract,
                &rule,
                (
                    &format!("(SELECT * FROM {copied} WHERE {in_bucket})"),
                    &main,
                    &history,
                ),
                &in_bucket,
                Stamp {
                    edition: Some(after),
                    ..stamp
                },
            )?;
            println!(
                "silver-refresh {table} bucket {}: {rows} rows and {markers} removal markers for {after}, held after it",
                bucket.label()
            );
            report.seam_rows += rows + markers;
            // Under another edition, so in files of their own; named after every bucket's.
            if rows + markers > 0 {
                appended.push(("rc_seam_rows", every.len() + index));
            }
        }
        for (rows, number) in appended {
            if hash_buckets.is_some() {
                // Split by hash bucket once, after the last compare bucket: per compare bucket it
                // would be thirty-two small files each.
                stage.connection().execute_batch(&format!(
                    "CREATE TABLE IF NOT EXISTS rc_all AS SELECT * FROM {rows} WITH NO DATA; \
                     INSERT INTO rc_all BY NAME SELECT * FROM {rows}"
                ))?;
                gathered = true;
                continue;
            }
            files.extend(stage.write_split(
                &shape,
                &format!("SELECT * FROM {rows}"),
                &staged_name(table.as_str(), release.identity, number),
                STAGED_FILE_BYTES,
            )?);
        }
    }
    if let Some(change) = &history_change {
        change.check(table.as_str())?;
    }
    report.history = history_change;
    if let (Some(buckets), true) = (hash_buckets, gathered) {
        files = stage.write_bucketed(
            &shape,
            "rc_all",
            rule.key[0],
            buckets,
            &staged_name(table.as_str(), release.identity, 0),
            STAGED_FILE_BYTES,
        )?;
    }
    if ended > 0 {
        println!("silver-refresh {table}: {ended} keys the table never held are kept as they last were, marked removed");
        report.removed_keys += ended;
        files.extend(stage.write_split(
            &shape,
            "SELECT * FROM ended_rows",
            &staged_name(table.as_str(), release.identity, every.len()),
            STAGED_FILE_BYTES,
        )?);
    }
    let mut staged_rows = 0_u64;
    for file in &files {
        report.staged_bytes += std::fs::metadata(&file.local_path)?.len();
        let rows: i64 = stage.connection().query_row(
            &format!(
                "SELECT count(*) FROM read_parquet({})",
                literal(&file.local_path.to_string_lossy().replace('\\', "/"))
            ),
            [],
            |row| row.get(0),
        )?;
        staged_rows += u64::try_from(rows)?;
    }
    report.staged_files = files.len();
    report.changed_key_rows = staged_rows
        .checked_sub(report.removed_keys + report.seam_rows)
        .context(
            "the staged files hold fewer rows than the removal markers and the edition after's",
        )?;
    report.compare_seconds = seconds(started);

    // The one write: the release's objects, its change record, its edition and its version in
    // the snapshot's summary, and the edition's durable record in the same commit.
    let version = edition
        .clone()
        .unwrap_or_else(|| run_at.naive_utc().to_string());
    let mut summary = BTreeMap::from([
        (
            CHANGE_RECORD_KEY.to_owned(),
            CHANGE_RECORD_RELEASE_COMPARE.to_owned(),
        ),
        (
            CHANGED_KEY_ROWS_KEY.to_owned(),
            report.changed_key_rows.to_string(),
        ),
        (REMOVED_KEYS_KEY.to_owned(), report.removed_keys.to_string()),
        (RELEASE_VERSION_KEY.to_owned(), version),
    ]);
    summary.extend(read);
    if let Some(rebuild) = release.rebuild {
        summary.insert(code_change::COMMIT_SUMMARY.to_owned(), rebuild.to_owned());
    }
    let mut properties = BTreeMap::new();
    if let Some(edition) = &edition {
        // The commit's own field is what the table stands at.
        let field = if release.past {
            lakehouse_domain::PAST_EDITION_PROPERTY
        } else {
            EDITION_KEY
        };
        summary.insert(field.to_owned(), edition.clone());
        // Read by its key alone (`lakehouse_ingest.read_editions`); the value says when.
        properties.insert(
            format!("{EDITION_KEY}.{edition}"),
            run_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        );
    }
    // What the release's rows become: every row read, the
    // ones another row of their key beat, and the current rows they stand in for: all of them, or
    // those of the buckets a release of some buckets covers.
    let committed_rows = rule.as_committed(&copied);
    let account = if release.past || !outranked.is_empty() {
        let mut account = RowAccount::changing_of(Unit::Rows, table_contract);
        let read = rows_by_group(stage.connection(), &copied, &account)?;
        account
            .read_all(&read)
            .dropped_all(Reason::NEWER_EDITION_HELD, &read);
        account
    } else if scope.is_some() || changes {
        release_account(
            stage.connection(),
            table_contract,
            &committed_rows,
            Replaces::CurrentOf {
                table: &main,
                covered: "TRUE",
            },
        )?
    } else if target.release_buckets_only {
        let covered = every
            .iter()
            .map(|bucket| format!("({})", bucket.predicate(rule.key[0], length)))
            .collect::<Vec<_>>()
            .join(" OR ");
        release_account(
            stage.connection(),
            table_contract,
            &committed_rows,
            Replaces::CurrentOf {
                table: &main,
                covered: &covered,
            },
        )?
    } else {
        release_account(
            stage.connection(),
            table_contract,
            &committed_rows,
            Replaces::All,
        )?
    };
    let mut account = account;
    if release.laid_on.is_some() {
        let ended = rows_by_group(stage.connection(), "spoken_for", &account)?;
        account
            .read_all(&ended)
            .dropped_all(Reason::DUPLICATE_KEY, &ended);
    }
    add_held(stage.connection(), table_contract, &copied, &mut account)?;
    account
        .cells(&release.said.cells)
        .unkept(&release.said.unkept)
        .read_all(&folded)
        .dropped_all(Reason::DUPLICATE_KEY, &folded);
    let started = Instant::now();
    let outcome = committer
        .append_at_head_recording(
            DataAppend {
                table_name: table,
                contract: table_contract,
                files: &files,
                batch: release.objects,
                already_ingested: &ingested,
                summary,
                account: &account,
            },
            head,
            properties,
        )
        .await?;
    drop(stage);
    report.commit_seconds = seconds(started);
    committed(report, outcome, staged_rows, &copies)
}

/// The report of a release whose one commit returned `outcome`; its copy is removed, for the
/// release is in `main`.
fn committed(
    mut report: ReleaseAppend,
    outcome: AppendOutcome,
    staged_rows: u64,
    copies: &Path,
) -> anyhow::Result<ReleaseAppend> {
    if let AppendOutcome::Appended {
        snapshot,
        added_records,
        ..
    } = outcome
    {
        ensure!(
            added_records == staged_rows,
            "the commit of {} added {added_records} rows, not the {staged_rows} staged",
            report.table
        );
        report.outcome = "appended";
        report.snapshot_id = Some(snapshot.snapshot_id);
    }
    if copies.exists() {
        std::fs::remove_dir_all(copies)
            .with_context(|| format!("cannot remove {}", copies.display()))?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use anyhow::Context as _;
    use chrono::Utc;
    use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;

    use super::{
        ended_rows, fits, laid, main_copy, newer_editions, one_value, release_copy, spoken_for,
        staged_name, within, Release, Said, COPY_MARKER,
    };
    use crate::{
        duckdb_parquet_stage::DuckDbParquetStage,
        release_compare_stage::{compare_bucket, Bucket, BucketChanges, CompareRule, Stamp},
        remote_lakehouse_job::silver_refresh::lane::Lane,
    };

    #[test]
    fn a_staged_file_is_named_by_its_table_release_and_bucket_never_by_the_run() {
        let name = staged_name("silver.land_use_plan", "vworldkr-land-use-plan:20991109", 7);
        assert_eq!(
            name,
            staged_name("silver.land_use_plan", "vworldkr-land-use-plan:20991109", 7)
        );
        assert!(
            name.starts_with("land-use-plan-") && name.ends_with("-b0007"),
            "{name}"
        );
        assert!(
            name.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
            "{name}"
        );
        assert_ne!(
            name,
            staged_name("silver.land_use_plan", "vworldkr-land-use-plan:20991209", 7)
        );
    }

    /// A price release speaks for its own year: a lot it lacks leaves that year alone, and an earlier
    /// edition is ordered only among those of its year, however late it arrives.
    #[test]
    fn a_release_is_compared_and_ordered_within_the_year_it_speaks_for() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        let lane = Lane::named("land-individual-price").contract()?;
        let scope = lane.compare_release_scope.as_deref().context("a year")?;
        let contract = industrial_complex_lakehouse_contract_by_table_name(&lane.table)
            .context("the price table")?;
        let rule = CompareRule::of(contract, &lane.compare_content)?;
        let table = |name: &str, rows: &str| -> anyhow::Result<()> {
            let given = [
                "pnu",
                "base_year",
                "base_month",
                "price_per_m2",
                "source_snapshot_id",
                "ingested_at_utc",
            ];
            let columns = contract
                .columns
                .iter()
                .map(|column| match column.name {
                    "ingested_at_utc" => {
                        "to_timestamp(ingested_at_utc) AS ingested_at_utc".to_owned()
                    }
                    name if given.contains(&name) => name.to_owned(),
                    name => format!("CAST(NULL AS VARCHAR) AS {name}"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            Ok(stage.connection().execute_batch(&format!(
                "CREATE TABLE {name} AS SELECT {columns} FROM (VALUES {rows}) v({})",
                given.join(", ")
            ))?)
        };
        table(
            "main_rows",
            "('9999910100100010000', '2098', '1', '10', 'p:20981231', 1),
             ('9999910100100020000', '2098', '1', '20', 'p:20981231', 1),
             ('9999910100100010000', '2099', '1', '11', 'p:20990501', 2),
             ('9999910100100020000', '2099', '1', '21', 'p:20990501', 2)",
        )?;
        table(
            "release_rows",
            "('9999910100100010000', '2099', '1', '11', 'p:20991101', 3),
             ('9999910100100010000', '2099', '7', '12', 'p:20991101', 3)",
        )?;
        let year = one_value(&stage, contract, "release_rows", scope)?;
        let main = within("main_rows", scope, &year);
        let found = compare_bucket(
            &stage,
            contract,
            &rule,
            "release_rows",
            &main,
            &Bucket::All.predicate("pnu", 0),
            Stamp {
                source_snapshot_id: "p:20991101",
                edition: Some("p:20991101"),
                run_at: chrono::DateTime::from_timestamp(9, 0).context("an instant")?,
            },
        )?;
        // July's price is new, the lot without a row this year goes from this year alone.
        assert_eq!(
            found,
            BucketChanges {
                changed_keys: 1,
                removed_keys: 1,
                fewer_row_keys: 0,
            }
        );
        let years: i64 = stage.connection().query_row(
            "SELECT count(DISTINCT base_year) FROM rc_changes",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(years, 1);
        let newer = |year: &str, edition: &str| {
            newer_editions(
                &stage,
                contract,
                &within("main_rows", scope, year),
                ("source_snapshot_id", edition),
                &std::collections::BTreeSet::new(),
            )
        };
        assert_eq!(newer("1990", "p:19901231")?, Vec::<String>::new());
        assert_eq!(newer("2098", "p:20980531")?, ["p:20981231"]);
        // A file of two years says for neither which lots it lacks.
        assert!(one_value(&stage, contract, "main_rows", scope).is_err());
        Ok(())
    }

    /// A vintage, the changes after it, then both again under new code: every row is the new code's afterwards, whether a
    /// change named it or not, and a change or a row the new code refuses leaves nothing of the old code's behind.
    #[test]
    fn a_table_its_changes_were_laid_on_is_made_again_whole_by_new_code() -> anyhow::Result<()> {
        const VINTAGE: &str = "synthetic:20990101";
        const CHANGED: &str = "synthetic:20990101n20990105n00005";
        let work = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(work.path())?;
        let (contract, rule) = fits("silver.juso_road_address", &["road_name".to_owned()])?;
        let removal = crate::silver_changes::removal_column(contract).context("keeps markers")?;
        // The table's own order: what a compare writes is put in by position.
        let table = |name: &str, identity: &str, rows: &str| {
            stage.connection().execute_batch(&format!(
                "CREATE TABLE {name} AS SELECT 'p' AS pnu, road_address_management_no, '99999' AS sigungu_code, \
                 '9999901' AS road_code, road_name, false AS underground, \
                 CAST(1 AS INTEGER) AS building_main_no, CAST(0 AS INTEGER) AS building_sub_no, \
                 'r' AS source_record_id, '{identity}' AS source_snapshot_id, \
                 TIMESTAMPTZ '2099-01-01 00:00:00+00' AS ingested_at_utc, CAST({removal} AS VARCHAR) AS {removal} \
                 FROM (VALUES {rows}) t(road_address_management_no, road_name, {removal})"
            ))
        };
        table(
            "old_vintage",
            VINTAGE,
            "('a', 'old', NULL), ('b', 'old', NULL), ('c', 'old', NULL), ('e', 'old', NULL), ('f', 'old', NULL)",
        )?;
        table(
            "old_changes",
            CHANGED,
            "('b', 'old, changed', NULL), ('c', '-', 'removed'), ('d', 'old, changed', NULL), \
             ('e', 'old, changed', NULL), ('f', 'old, changed', NULL)",
        )?;
        table(
            "new_vintage",
            VINTAGE,
            "('a', 'new', NULL), ('b', 'new', NULL), ('c', 'new', NULL), ('e', 'new', NULL)",
        )?;
        table(
            "new_changes",
            CHANGED,
            "('b', 'new, changed', NULL), ('c', '-', 'removed'), ('d', 'new, changed', NULL)",
        )?;
        stage
            .connection()
            .execute_batch("CREATE TABLE history AS SELECT * FROM old_vintage WITH NO DATA")?;
        let current = contract
            .current_row_latest()
            .context("a newest row per key")?
            .current_rows_sql(
                "history",
                &["road_address_management_no", "road_name"],
                "TRUE",
            );
        let append = |release: &str, main: &str, identity: &str, run: i64| -> anyhow::Result<()> {
            let newer = newer_editions(
                &stage,
                contract,
                "history",
                ("source_snapshot_id", identity),
                &std::collections::BTreeSet::new(),
            )?;
            anyhow::ensure!(newer.is_empty(), "{identity} is older than {newer:?}");
            let stamp = Stamp {
                source_snapshot_id: identity,
                edition: Some(identity),
                run_at: chrono::DateTime::from_timestamp(run, 0).context("an instant")?,
            };
            compare_bucket(&stage, contract, &rule, release, main, "TRUE", stamp)?;
            Ok(stage
                .connection()
                .execute_batch("INSERT INTO history SELECT * FROM rc_changes")?)
        };
        append("old_vintage", "history", VINTAGE, 1)?;
        let (standing, spoken) =
            spoken_for(&stage, contract, &rule, &[], "old_changes", "history")?;
        append(&standing, &spoken, CHANGED, 2)?;
        let release = laid(
            &stage,
            contract,
            &rule,
            &[],
            ("new_changes", CHANGED),
            "new_vintage",
        )?;
        assert_eq!(
            one_value(&stage, contract, &release, "source_snapshot_id")?,
            CHANGED
        );
        append(&release, "history", CHANGED, 3)?;
        let now = stage
            .connection()
            .prepare(&format!("SELECT * FROM ({current}) ORDER BY 1"))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        let is = now.iter().map(|(key, name)| format!("{key}: {name}"));
        assert_eq!(
            is.collect::<Vec<_>>(),
            ["a: new", "b: new, changed", "d: new, changed", "e: new"]
        );
        Ok(())
    }

    #[test]
    fn changes_are_compared_for_the_keys_they_name_and_end_the_ones_they_mark() -> anyhow::Result<()>
    {
        let work = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(work.path())?;
        let (contract, rule) = fits("silver.juso_road_address", &["pnu".to_owned()])?;
        let removal = crate::silver_changes::removal_column(contract).context("keeps markers")?;
        let row = |name: &str, rows: &str| {
            format!(
                "CREATE TABLE {name} AS SELECT road_address_management_no, pnu, '99999' AS sigungu_code, \
                 '9999901' AS road_code, '가상로' AS road_name, false AS underground, \
                 CAST(1 AS INTEGER) AS building_main_no, CAST(0 AS INTEGER) AS building_sub_no, \
                 'r' AS source_record_id, '{name}' AS source_snapshot_id, \
                 TIMESTAMPTZ '2099-01-01 00:00:00+00' AS ingested_at_utc, {removal} \
                 FROM (VALUES {rows}) t(road_address_management_no, pnu, {removal})"
            )
        };
        stage.connection().execute_batch(&format!(
            "{}; {};",
            row("a_base", "('99a', 'p1', NULL), ('99b', 'p2', NULL), ('99c', 'p3', NULL), ('99d', 'p4', NULL)"),
            row("b_changes", "('99a', 'p9', NULL), ('99b', 'p2', NULL), ('99c', '-', 'removed'), ('99x', '-', 'removed'), ('99e', 'p5', NULL)"),
        ))?;
        let (release, main) = spoken_for(&stage, contract, &rule, &[], "b_changes", "a_base")?;
        let found = compare_bucket(
            &stage,
            contract,
            &rule,
            &release,
            &main,
            "TRUE",
            Stamp {
                source_snapshot_id: "b_changes",
                edition: Some("b_changes"),
                run_at: Utc::now(),
            },
        )?;
        // 99a moved and 99e is new; 99b says what it said, 99d is not spoken of, and 99x was never held.
        assert_eq!((found.changed_keys, found.removed_keys), (2, 1));
        let ended: (String, String) = stage.connection().query_row(
            &format!(
                "SELECT road_address_management_no, pnu FROM rc_changes WHERE {}",
                crate::silver_changes::removed(contract)
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(ended, ("99c".to_owned(), "p3".to_owned()));

        // What an ended key last was is kept of 99x alone: 99c was held, and 99e is given again.
        stage.connection().execute_batch(&row(
            "d_changes",
            "('99c', 'p8', 'ended'), ('99e', 'p8', 'ended'), ('99x', 'p7', 'ended')",
        ))?;
        let held = (release.as_str(), "a_base");
        let kept = |stated: &str| ended_rows(&stage, contract, &rule, stated, held, Utc::now());
        assert_eq!(kept("d_changes")?, 1);
        let last: String = stage.connection().query_row(
            &format!(
                "SELECT concat_ws(' ', road_address_management_no, pnu, {removal}) FROM ended_rows"
            ),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(last, "99x p7 removed");
        assert_eq!(kept("(SELECT * FROM d_changes WHERE false)")?, 0);

        // An ending that names its row by another column ends the row held under that name, not one the release gives.
        stage.connection().execute_batch(&row(
            "c_changes",
            "('-', 'p4', 'removed'), ('-', 'p1', 'removed'), ('99a', 'p1', NULL), ('-', 'p0', 'removed')",
        ))?;
        spoken_for(&stage, contract, &rule, &["pnu"], "c_changes", "a_base")?;
        let spoken: String = stage.connection().query_row(
            "SELECT string_agg(road_address_management_no, ' ' ORDER BY road_address_management_no) FROM spoken_for",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(spoken, "99a 99d");
        Ok(())
    }

    /// `main` is read once: a copy of the snapshot is made, a whole copy of the same snapshot is
    /// read again without touching `main`, and another snapshot's copy is removed.
    #[test]
    fn main_is_copied_once_per_snapshot_and_another_snapshots_copy_is_removed() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        // Inside the stage's own directory: the only place this stage may read and write.
        let work = std::fs::read_dir(root.path())?
            .next()
            .context("the stage directory")??
            .path();
        let count = |relation: &str| -> anyhow::Result<i64> {
            Ok(stage.connection().query_row(
                &format!("SELECT count(*) FROM {relation}"),
                [],
                |row| row.get(0),
            )?)
        };
        stage
            .connection()
            .execute_batch("CREATE TABLE main_rows AS SELECT 1 AS k UNION ALL SELECT 2")?;
        let first = main_copy(&stage, "main_rows", 7, &work)?;
        assert_eq!(count(&first)?, 2);
        // Planted: the source moves; the same snapshot's copy is what is read.
        stage
            .connection()
            .execute_batch("INSERT INTO main_rows VALUES (3)")?;
        assert_eq!(main_copy(&stage, "main_rows", 7, &work)?, first);
        assert_eq!(count(&first)?, 2);
        // The next snapshot: its own copy, and the old one is gone.
        let second = main_copy(&stage, "main_rows", 8, &work)?;
        assert_eq!(count(&second)?, 3);
        assert!(!work.join("main-7.parquet").exists());
        assert!(!work.join("main-8.partial").exists());
        Ok(())
    }

    /// A whole copy of this release is not made again (a run whose commit was
    /// refused compares from it), and a copy of another release is never read as this one's.
    #[test]
    fn a_whole_copy_of_the_release_is_kept_and_another_releases_copy_is_made_again(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        let contract = industrial_complex_lakehouse_contract_by_table_name("silver.land_use_plan")
            .context("the land use plan table")?;
        // Inside the stage's own directory: the only place this stage may read and write.
        let work = std::fs::read_dir(root.path())?
            .next()
            .context("the stage directory")??
            .path();
        let handoff = work.join("handoff.jsonl.gz");
        let line = |release: &str| {
            let row: serde_json::Map<String, serde_json::Value> = contract
                .columns
                .iter()
                .map(|column| {
                    let value = match column.name {
                        "pnu" => "9999910100100010000".into(),
                        "source_snapshot_id" => release.into(),
                        "ingested_at_utc" => "2099-01-01T00:00:00Z".into(),
                        name if crate::silver_changes::removal_column(contract) == Some(name) => {
                            serde_json::Value::Null
                        }
                        _ => "x".into(),
                    };
                    (column.name.to_owned(), value)
                })
                .collect();
            serde_json::Value::Object(row).to_string()
        };
        let write = |release: &str| -> anyhow::Result<()> {
            let mut file = flate2::write::GzEncoder::new(
                std::fs::File::create(&handoff)?,
                flate2::Compression::fast(),
            );
            writeln!(file, "{}", line(release))?;
            file.finish()?;
            Ok(())
        };
        let urls = [handoff.to_string_lossy().replace('\\', "/")];
        let objects = ["bronze/source=synthetic/a.zip".to_owned()];
        let said = Said::default();
        let release = |identity: &'static str| Release {
            identity,
            objects: &objects,
            received: &[],
            handoffs: &urls,
            expected_rows: None,
            work_store: None,
            said: &said,
            rebuild: None,
            changes: false,
            named_by: &[],
            laid_on: None,
            past: false,
        };
        let directory = work.join("release-copy");
        write("e1")?;
        let (copy, rows) = release_copy(&stage, contract, &release("e1"), &directory)?;
        assert_eq!(rows, 1);
        assert!(copy.is_file() && directory.join(COPY_MARKER).is_file());
        // The handoff is gone: a whole copy of e1 is not read from it again.
        std::fs::remove_file(&handoff)?;
        assert_eq!(
            release_copy(&stage, contract, &release("e1"), &directory)?.1,
            1
        );
        // Another release: the copy there is not its copy, and without a handoff none is made.
        assert!(release_copy(&stage, contract, &release("e2"), &directory).is_err());
        assert!(!directory.join(COPY_MARKER).exists());
        write("e2")?;
        assert_eq!(
            release_copy(&stage, contract, &release("e2"), &directory)?.1,
            1
        );
        Ok(())
    }
}
